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
const GAME_WRITES: [&str; 9] = [
    "write_memory",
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

fn same(a: &Path, b: &Path) -> bool {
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
        turn.files.push(ChangedFile {
            path: path.to_owned(),
            original: std::fs::read(path).ok(),
            status: Status::Changed,
            applied: false,
        });
        true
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

    fn put_back(f: &mut ChangedFile) {
        let _ = match &f.original {
            None => std::fs::remove_file(&f.path),
            Some(bytes) => std::fs::write(&f.path, bytes),
        };
        f.status = Status::Undone;
    }

    /// Puts files of a turn back as they were before it (all when `path` is None).
    pub fn undo(&mut self, turn: usize, path: Option<&Path>) {
        let Some(t) = self.turns.get_mut(turn) else {
            return;
        };
        for f in t
            .files
            .iter_mut()
            .filter(|f| f.applied && f.status != Status::Undone)
        {
            if path.is_none_or(|p| same(&f.path, p)) {
                Self::put_back(f);
            }
        }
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

    /// Restores every file changed since the turn of `user_item_id` (that turn included), latest turns first so each
    /// ends at its earliest content. Answers the files restored, and the save state from before the game was first
    /// changed in those turns, if any.
    pub fn restore_to(&mut self, user_item_id: &str) -> (Vec<PathBuf>, Option<PathBuf>) {
        let Some(from) = self
            .turns
            .iter()
            .position(|t| t.user_item_id == user_item_id)
        else {
            return (Vec::new(), None);
        };
        let mut restored: Vec<PathBuf> = Vec::new();
        for t in self.turns[from..].iter_mut().rev() {
            for f in t.files.iter_mut().filter(|f| f.applied) {
                Self::put_back(f);
                if !restored.iter().any(|p| same(p, &f.path)) {
                    restored.push(f.path.clone());
                }
            }
        }
        let state = self.turns[from..].iter().find_map(|t| t.state.clone());
        (restored, state)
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
            .map(|f| json!({ "path": f.path.display().to_string(), "status": f.status.id(), "created": f.original.is_none() }))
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
        t.undo(1, Some(&b));
        assert!(!b.exists());
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "three");
        assert!(t.changed_since("u1"));
        let (restored, state) = t.restore_to("u1");
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "one");
        assert_eq!(restored.len(), 2);
        assert!(state.is_none());
        let card = t.card(0).unwrap().1;
        assert_eq!(card["files"][0]["status"], "undone");
        assert!(writes_game("mcp__ps2emulator__ps2_write_memory") && !writes_game("Write"));
        assert!(
            hook_matcher().starts_with("Edit|Write|MultiEdit|NotebookEdit|mcp__.*write_memory")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
