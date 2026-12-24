//! What Claude changed in a chat, for VS Code-style review and checkpoints (`server/src/chat/edits.ts`). Before a
//! file-editing tool runs (a PreToolUse hook the session registers, or failing that the tool call appearing in the
//! stream), the file's content is saved once per turn. The chat then shows the turn's changed files with Keep and
//! Undo, and "restore to before this message" puts back every file changed since. A turn that changed the running
//! game (wrote memory, applied a cheat) keeps the save state taken just before, to load it again.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

pub const EDIT_TOOLS: [&str; 4] = ["Edit", "Write", "MultiEdit", "NotebookEdit"];

/// The callback id of the snapshot hook.
pub const SNAPSHOT_HOOK: &str = "cds-snapshot";

/// Tools that change the running game, by the end of their name (any emulator's MCP server, or Studio's).
const GAME_WRITES: [&str; 10] = [
    "write_memory",
    "memory_patch",
    "set_register",
    "cds_apply",
    "set_patch",
    "enable_patch",
    "add_cheat",
    "enable_cheat",
    "cheat_apply",
    "load_state",
];

/// Whether a tool changes the running game: an MCP tool whose name ends in one of `GAME_WRITES`.
pub fn writes_game(tool: &str) -> bool {
    tool.starts_with("mcp__") && GAME_WRITES.iter().any(|w| tool.ends_with(w))
}

/// The PreToolUse matcher: file edits and the tools that change the game.
pub fn hook_matcher() -> String {
    let games: Vec<String> = GAME_WRITES.iter().map(|w| format!("mcp__.*{w}")).collect();
    format!("{}|{}", EDIT_TOOLS.join("|"), games.join("|"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Changed,
    Kept,
    Undone,
}

impl Status {
    fn id(self) -> &'static str {
        match self {
            Status::Changed => "changed",
            Status::Kept => "kept",
            Status::Undone => "undone",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChangedFile {
    pub path: PathBuf,
    /// What the file held before (None: Claude created it).
    pub original: Option<Vec<u8>>,
    /// The file was there but could not be read (another program held it), so it cannot be put back.
    pub unreadable: bool,
    pub status: Status,
    /// An edit to it ran. Claude Code runs the hook before asking for approval, so a denied edit leaves a snapshot
    /// of a file that did not change: only applied files are shown and restored.
    pub applied: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Turn {
    /// The user message that started it.
    pub user_item_id: String,
    pub files: Vec<ChangedFile>,
    /// The save state taken before the turn first changed the game, and whether it was loaded again.
    pub state: Option<PathBuf>,
    pub state_loaded: bool,
}

pub fn same(a: &Path, b: &Path) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

/// The file a tool call edits, absolute (relative paths are the chat folder's).
pub fn edited_path(tool: &str, input: &Value, cwd: Option<&Path>) -> Option<PathBuf> {
    if !EDIT_TOOLS.contains(&tool) {
        return None;
    }
    let p = input
        .get("file_path")
        .or_else(|| input.get("notebook_path"))
        .and_then(Value::as_str)?;
    let p = PathBuf::from(p);
    Some(if p.is_absolute() {
        p
    } else {
        cwd.map(|c| c.join(&p)).unwrap_or(p)
    })
}

/// What `EditTracker::restore_to` did.
#[derive(Debug, Default)]
pub struct Restored {
    pub files: Vec<PathBuf>,
    /// The files that could not be put back, and why.
    pub problems: Vec<String>,
    pub state: Option<PathBuf>,
}

#[derive(Default)]
pub struct EditTracker {
    pub turns: Vec<Turn>,
}

impl EditTracker {
    pub fn start_turn(&mut self, user_item_id: &str) {
        self.turns.push(Turn {
            user_item_id: user_item_id.to_owned(),
            ..Default::default()
        });
    }

    pub fn current(&mut self) -> Option<&mut Turn> {
        self.turns.last_mut()
    }

    /// Saves a file's content before its first edit this turn. True when newly saved.
    pub fn snapshot(&mut self, path: &Path) -> bool {
        let Some(turn) = self.turns.last_mut() else {
            return false;
        };
        if turn.files.iter().any(|f| same(&f.path, path)) {
            return false;
        }
        let (original, unreadable) = match std::fs::read(path) {
            Ok(bytes) => (Some(bytes), false),
            Err(e) => (None, e.kind() != std::io::ErrorKind::NotFound),
        };
        turn.files.push(ChangedFile {
            path: path.to_owned(),
            original,
            unreadable,
            status: Status::Changed,
            applied: false,
        });
        true
    }

    /// Keeps what a file held before its first edit this turn, as told by an engine that writes files before (or
    /// while) it tells of them.
    pub fn snapshot_as(&mut self, path: &Path, before: super::engine::Before) {
        use super::engine::Before;
        let Some(turn) = self.turns.last_mut() else {
            return;
        };
        if turn.files.iter().any(|f| same(&f.path, path)) {
            return;
        }
        turn.files.push(ChangedFile {
            path: path.to_owned(),
            unreadable: before == Before::Unknown,
            original: match before {
                Before::Was(bytes) => Some(bytes),
                Before::Missing | Before::Unknown => None,
            },
            status: Status::Changed,
            applied: false,
        });
    }

    /// An edit to the file ran this turn. True when that is news.
    pub fn applied(&mut self, path: &Path) -> bool {
        let Some(f) = self
            .turns
            .last_mut()
            .and_then(|t| t.files.iter_mut().find(|f| same(&f.path, path)))
        else {
            return false;
        };
        if f.applied {
            return false;
        }
        f.applied = true;
        true
    }

    /// Puts the file back as it was, or says why it could not be.
    fn put_back(f: &ChangedFile) -> Result<(), String> {
        let done = match &f.original {
            None if f.unreadable => {
                return Err(format!(
                    "What {} held before the change is not known, so it cannot be put back.",
                    f.path.display()
                ));
            }
            None => match std::fs::remove_file(&f.path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            },
            Some(bytes) => crate::base::safe_file::write(&f.path, bytes),
        };
        done.map_err(|e| format!("{} could not be put back: {e}", f.path.display()))
    }

    /// Puts files of a turn back as they were before it (all when `path` is None). Answers what could not be.
    pub fn undo(&mut self, turn: usize, path: Option<&Path>) -> Vec<String> {
        let mut problems = Vec::new();
        let Some(t) = self.turns.get_mut(turn) else {
            return problems;
        };
        for f in t
            .files
            .iter_mut()
            .filter(|f| f.applied && f.status != Status::Undone)
        {
            if path.is_none_or(|p| same(&f.path, p)) {
                match Self::put_back(f) {
                    Ok(()) => f.status = Status::Undone,
                    Err(e) => problems.push(e),
                }
            }
        }
        problems
    }

    pub fn keep(&mut self, turn: usize, path: Option<&Path>) {
        let Some(t) = self.turns.get_mut(turn) else {
            return;
        };
        for f in t.files.iter_mut().filter(|f| f.status == Status::Changed) {
            if path.is_none_or(|p| same(&f.path, p)) {
                f.status = Status::Kept;
            }
        }
    }

    /// Restores every file changed since the turn of `user_item_id` (that turn included) to what it held before the
    /// first of those changes; files whose changes were all undone already are left as they are now. Answers the files
    /// restored, what could not be, and the save state from before the game was first changed in those turns, if any.
    pub fn restore_to(&mut self, user_item_id: &str) -> Restored {
        let Some(from) = self
            .turns
            .iter()
            .position(|t| t.user_item_id == user_item_id)
        else {
            return Restored::default();
        };
        let turns = &mut self.turns[from..];
        let mut restored = Restored {
            state: turns.iter().find_map(|t| t.state.clone()),
            ..Default::default()
        };
        let mut paths: Vec<PathBuf> = Vec::new();
        for f in turns.iter().flat_map(|t| &t.files) {
            if f.applied && f.status != Status::Undone && !paths.iter().any(|p| same(p, &f.path)) {
                paths.push(f.path.clone());
            }
        }
        for path in paths {
            let mut changes: Vec<&mut ChangedFile> = turns
                .iter_mut()
                .flat_map(|t| t.files.iter_mut())
                .filter(|f| f.applied && same(&f.path, &path))
                .collect();
            match Self::put_back(changes[0]) {
                Ok(()) => {
                    changes.iter_mut().for_each(|f| f.status = Status::Undone);
                    restored.files.push(path);
                }
                Err(e) => restored.problems.push(e),
            }
        }
        restored
    }

    /// Whether anything changed at or after the turn of `user_item_id`, so it can be restored.
    pub fn changed_since(&self, user_item_id: &str) -> bool {
        self.turns
            .iter()
            .skip_while(|t| t.user_item_id != user_item_id)
            .any(|t| t.files.iter().any(|f| f.applied) || t.state.is_some())
    }

    /// A turn's card, as the web build saves it: `{ kind: "edits", id, turn, userItemId, files, state }`.
    pub fn card(&self, turn: usize) -> Option<(String, Value)> {
        let t = self.turns.get(turn)?;
        let files: Vec<Value> = t
            .files
            .iter()
            .filter(|f| f.applied)
            .map(|f| json!({ "path": f.path.display().to_string(), "status": f.status.id(), "created": f.original.is_none() && !f.unreadable }))
            .collect();
        if files.is_empty() && t.state.is_none() {
            return None;
        }
        let id = format!("edits:{}", t.user_item_id);
        Some((
            id.clone(),
            json!({
                "kind": "edits", "id": id, "turn": turn, "userItemId": t.user_item_id, "files": files,
                "state": t.state.as_ref().map(|p| p.display().to_string()), "stateLoaded": t.state_loaded,
            }),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undoes_and_restores_what_claude_changed() {
        let dir = std::env::temp_dir().join(format!("cds-edits-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        std::fs::write(&a, "one").unwrap();
        let mut t = EditTracker::default();
        t.start_turn("u1");
        assert!(t.snapshot(&a) && !t.snapshot(&a));
        std::fs::write(&a, "two").unwrap();
        assert!(t.applied(&a) && !t.applied(&a));
        t.start_turn("u2");
        t.snapshot(&a);
        t.snapshot(&b);
        std::fs::write(&a, "three").unwrap();
        std::fs::write(&b, "new").unwrap();
        t.applied(&a);
        t.applied(&b);
        // Undo the second turn's b only: it was created, so it goes.
        assert!(t.undo(1, Some(&b)).is_empty());
        assert!(!b.exists());
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "three");
        assert!(t.changed_since("u1"));
        // Made again by hand since: restoring leaves it.
        std::fs::write(&b, "mine").unwrap();
        let restored = t.restore_to("u1");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "mine");
        assert_eq!(restored.files, std::slice::from_ref(&a));
        assert!(restored.problems.is_empty() && restored.state.is_none());
        let card = t.card(0).unwrap().1;
        assert_eq!(card["files"][0]["status"], "undone");
        assert!(writes_game("mcp__ps2emulator__ps2_write_memory") && !writes_game("Write"));
        assert!(
            hook_matcher().starts_with("Edit|Write|MultiEdit|NotebookEdit|mcp__.*write_memory")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn a_file_held_by_another_program_is_never_deleted_or_called_undone() {
        use std::os::windows::fs::OpenOptionsExt;
        let hold = |path: &Path| {
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(path)
                .unwrap()
        };
        let dir = std::env::temp_dir().join(format!("cds-edits-held-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        std::fs::write(&a, "one").unwrap();
        std::fs::write(&b, "one").unwrap();
        let mut t = EditTracker::default();
        t.start_turn("u1");
        // Held while it was to be read: what it held is not known.
        let held = hold(&a);
        t.snapshot(&a);
        drop(held);
        t.snapshot(&b);
        std::fs::write(&a, "two").unwrap();
        std::fs::write(&b, "two").unwrap();
        t.applied(&a);
        t.applied(&b);
        // Held while it was to be put back.
        let held = hold(&b);
        assert_eq!(t.undo(0, None).len(), 2);
        drop(held);
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "two");
        let card = t.card(0).unwrap().1;
        assert_eq!(card["files"][0]["created"], false);
        assert_eq!(card["files"][1]["status"], "changed");
        // Free again: undone.
        assert_eq!(t.undo(0, None).len(), 1);
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "one");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
