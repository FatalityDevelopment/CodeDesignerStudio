//! Going on with a chat where it left off. Claude Code keeps each conversation as a file in its configuration folder,
//! `projects/<folder>/<session id>.jsonl`; older versions only find one from the folder it began in. So a chat keeps
//! that folder, and one saved without it (or a conversation begun in a terminal) is found by its file. When the
//! conversation itself is gone, Claude is given the saved chat as text instead of starting from nothing.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde_json::Value;

use super::{
    display::describe_tool,
    transcript::{ChatItem, Transcript},
};

/// How much of an old chat Claude is given as text: about 15k tokens, the latest of it.
pub const RECAP_CHARS: usize = 60_000;

/// The conversation's file in a configuration folder, wherever it began.
fn log_file(config: &Path, session: &str) -> Option<PathBuf> {
    // Ids are UUIDs: nothing that could leave the folder.
    if session.is_empty()
        || !session
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    std::fs::read_dir(config.join("projects"))
        .ok()?
        .flatten()
        .map(|dir| dir.path().join(format!("{session}.jsonl")))
        .find(|p| p.is_file())
}

/// The folder a conversation began in, from its file.
fn folder_of(file: &Path) -> Option<PathBuf> {
    let lines = BufReader::new(std::fs::File::open(file).ok()?).lines();
    // The first lines may be summaries, which name no folder.
    lines.take(50).map_while(Result::ok).find_map(|line| {
        let v: Value = serde_json::from_str(&line).ok()?;
        v.get("cwd")?.as_str().map(PathBuf::from)
    })
}

/// The folder a saved chat's conversation began in, for a chat saved without it.
pub fn conversation_folder(config: &Path, session: &str) -> Option<PathBuf> {
    folder_of(&log_file(config, session)?)
}

/// Whether Claude has answered in these items, so there is something to go on from.
pub fn has_answer(items: &[ChatItem]) -> bool {
    items.iter().any(|i| {
        matches!(
            i,
            ChatItem::Text { parent: None, .. } | ChatItem::Tool { parent: None, .. }
        )
    })
}

/// A saved chat as text for Claude, for when its conversation is gone: who said what and each tool's use, the oldest
/// left out past `max` bytes. None when Claude had not answered yet.
pub fn recap(items: &[ChatItem], max: usize) -> Option<String> {
    if !has_answer(items) {
        return None;
    }
    let cut = |text: &str, n: usize| {
        let mut short: String = text.chars().take(n).collect();
        if short.len() < text.len() {
            short.push('…');
        }
        short
    };
    let mut parts: Vec<String> = Vec::new();
    let mut used = 0;
    let mut left_out = false;
    for item in items.iter().rev() {
        let part = match item {
            ChatItem::User {
                text,
                queued: false,
                ..
            } => format!("User: {}", cut(text, 8_000)),
            ChatItem::Text {
                text, parent: None, ..
            } => format!("Assistant: {}", cut(text, 8_000)),
            ChatItem::Tool {
                name,
                input,
                result,
                parent: None,
                ..
            } => {
                let d = describe_tool(name, input);
                let what = d.target.map(|t| format!(" {t}")).unwrap_or_default();
                let result = result.as_deref().unwrap_or_default().trim();
                format!("[Tool: {}{what}]\n{}", d.verb, cut(result, 600))
            }
            _ => continue,
        };
        if used + part.len() > max {
            left_out = true;
            break;
        }
        used += part.len();
        parts.push(part);
    }
    if parts.is_empty() {
        return None;
    }
    parts.reverse();
    Some(format!(
        "<earlier-conversation>\nThis chat goes on from an earlier conversation that is no longer available to you, so \
         here it is as text{}. Go on from it as if it were your own. Tool results are shortened: read again what you \
         need.\n\n{}\n</earlier-conversation>",
        if left_out {
            " (its beginning is left out)"
        } else {
            ""
        },
        parts.join("\n\n")
    ))
}

/// A conversation Claude Code keeps (begun in a terminal or another program).
#[derive(Clone, Debug, PartialEq)]
pub struct CliSession {
    pub id: String,
    /// What was first asked.
    pub title: String,
    pub updated: u64,
    pub folder: PathBuf,
}

/// What the user typed in a line of a conversation's file; None for tool results and what Claude Code adds itself.
fn typed(line: &Value) -> Option<String> {
    let on = |k: &str| line.get(k).and_then(Value::as_bool) == Some(true);
    if line.get("type").and_then(Value::as_str) != Some("user")
        || on("isMeta")
        || on("isSidechain")
        || on("isCompactSummary")
    {
        return None;
    }
    let text = match line.get("message")?.get("content")? {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => return None,
    };
    // What Studio adds to a message for Claude only.
    let text = without_block(&text, "studio-context");
    let text = without_block(&text, "earlier-conversation");
    let text = text.trim();
    // A slash command's own record, and its output.
    if text.is_empty() || text.starts_with("<command-") || text.starts_with("<local-command-") {
        return None;
    }
    Some(text.to_owned())
}

/// `text` without its `<tag>…</tag>`.
fn without_block(text: &str, tag: &str) -> String {
    let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
    match (text.find(&open), text.rfind(&close)) {
        (Some(a), Some(b)) if a < b => format!("{}{}", &text[..a], &text[b + close.len()..]),
        _ => text.to_owned(),
    }
}

/// The conversations Claude Code keeps, the newest first, at most `limit`; those in `known` (chats already here)
/// left out.
pub fn cli_sessions(config: &Path, known: &[String], limit: usize) -> Vec<CliSession> {
    let mut files: Vec<(u64, PathBuf)> = std::fs::read_dir(config.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|dir| std::fs::read_dir(dir.path()).ok())
        .flatten()
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|f| {
            let at = f.metadata().ok()?.modified().ok()?;
            let ms = at.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64;
            Some((ms, f.path()))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files
        .into_iter()
        .filter(|(_, path)| {
            path.file_stem()
                .is_some_and(|id| !known.iter().any(|k| id == k.as_str()))
        })
        .filter_map(|(updated, path)| read_heading(&path, updated))
        .take(limit)
        .collect()
}

/// One of them, by its id.
pub fn cli_session(config: &Path, id: &str) -> Option<CliSession> {
    let path = log_file(config, id)?;
    let at = path.metadata().ok()?.modified().ok()?;
    read_heading(
        &path,
        at.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64,
    )
}

/// What a conversation is called and where it began, from the start of its file; None when nothing was asked in it.
fn read_heading(path: &Path, updated: u64) -> Option<CliSession> {
    let (mut folder, mut title) = (None, None);
    let lines = BufReader::new(std::fs::File::open(path).ok()?).lines();
    for line in lines.take(200).map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        folder = folder.or_else(|| v.get("cwd")?.as_str().map(PathBuf::from));
        title = title.or_else(|| typed(&v));
        if folder.is_some() && title.is_some() {
            break;
        }
    }
    let title: String = title?.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(CliSession {
        id: path.file_stem()?.to_string_lossy().into_owned(),
        title: title.chars().take(80).collect(),
        updated,
        folder: folder?,
    })
}

/// A conversation Claude Code keeps, as a chat's transcript.
pub fn read_session(config: &Path, session: &str) -> Option<Transcript> {
    let file = std::fs::File::open(log_file(config, session)?).ok()?;
    let mut t = Transcript::default();
    for (n, line) in BufReader::new(file)
        .lines()
        .map_while(Result::ok)
        .enumerate()
    {
        let Ok(mut v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if v.get("isSidechain").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if let Some(text) = typed(&v) {
            t.upsert(ChatItem::User {
                id: format!("user-{n}"),
                text,
                queued: false,
            });
            continue;
        }
        // Each block of a message is a line of its own with the message's id, so its place in the file tells them
        // apart.
        if v.get("type").and_then(Value::as_str) == Some("assistant")
            && let Some(m) = v.get_mut("message").and_then(Value::as_object_mut)
        {
            m.insert("id".into(), format!("log-{n}").into());
        }
        t.ingest(&v);
    }
    t.settle();
    t.session_id = Some(session.to_owned());
    (!t.items.is_empty()).then_some(t)
}

/// Where a conversation is branched to ask one of its messages differently: the last thing in it before the
/// message with this text that `later` others with the same text come after (an earlier part of the chat may have been
/// in another conversation, so they are counted from the end). None when the message is not found or begins the conversation (or what is
/// left of it after a compaction).
pub fn branch_point(config: &Path, session: &str, text: &str, later: usize) -> Option<String> {
    let file = std::fs::File::open(log_file(config, session)?).ok()?;
    // Each line's kind and the one before it, by its id.
    let mut lines: HashMap<String, (bool, Option<String>)> = HashMap::new();
    let mut found = Vec::new();
    for line in BufReader::new(file).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let Some(id) = s("uuid") else { continue };
        if typed(&v).is_some_and(|t| t == text.trim()) {
            found.push(s("parentUuid"));
        }
        let said = matches!(s("type").as_deref(), Some("assistant" | "user"));
        lines.insert(id, (said, s("parentUuid")));
    }
    let nth = found.len().checked_sub(later + 1)?;
    let mut at = found.swap_remove(nth)?;
    loop {
        match lines.remove(&at)? {
            (true, _) => return Some(at),
            (false, before) => at = before?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contrib::chat::transcript::ToolStatus;
    use serde_json::json;

    fn config(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cds-resume-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("projects").join("-w-game")).unwrap();
        dir
    }

    fn write(config: &Path, id: &str, lines: &[Value]) {
        let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(
            config
                .join("projects")
                .join("-w-game")
                .join(format!("{id}.jsonl")),
            text,
        )
        .unwrap();
    }

    fn user(text: &str) -> ChatItem {
        ChatItem::User {
            id: format!("u-{text}"),
            text: text.into(),
            queued: false,
        }
    }

    fn says(text: &str) -> ChatItem {
        ChatItem::Text {
            id: format!("t-{text}"),
            text: text.into(),
            parent: None,
        }
    }

    #[test]
    fn a_lost_conversation_goes_on_from_its_text() {
        assert_eq!(recap(&[user("hello")], 1000), None, "nothing answered yet");
        let items = [
            user("Where is the pad?"),
            ChatItem::Tool {
                id: "a".into(),
                name: "Grep".into(),
                input: json!({"pattern": "scePadRead"}),
                status: ToolStatus::Done,
                result: Some("2 matches".into()),
                parent: None,
                result_tokens: None,
            },
            ChatItem::Text {
                id: "sub".into(),
                text: "an agent's own words".into(),
                parent: Some("a".into()),
            },
            says("At 0x00123450."),
        ];
        let text = recap(&items, 1000).unwrap();
        let at = |s: &str| text.find(s).unwrap_or_else(|| panic!("no {s} in {text}"));
        assert!(at("User: Where is the pad?") < at("[Tool: Searched for scePadRead]"));
        assert!(at("2 matches") < at("Assistant: At 0x00123450."));
        assert!(!text.contains("an agent's own words"));
        // The latest is kept when it does not all fit.
        let text = recap(&items, 40).unwrap();
        assert!(text.contains("At 0x00123450.") && !text.contains("Where is the pad?"));
        assert!(text.contains("beginning is left out"));
    }

    #[test]
    fn finds_and_reads_a_conversation_begun_in_a_terminal() {
        let dir = config("read");
        let id = "468b53e2-69b2-4bf6-8938-2e85409615de";
        write(
            &dir,
            id,
            &[
                json!({"type": "summary", "summary": "x"}),
                json!({"type": "user", "isMeta": true, "cwd": "/w/game", "message": {"role": "user", "content": "caveat"}}),
                json!({"type": "user", "cwd": "/w/game", "message": {"role": "user", "content": "Find the  pad\n\n<studio-context>\nGame: X\n</studio-context>"}}),
                json!({"type": "assistant", "message": {"id": "m1", "role": "assistant", "content": [{"type": "text", "text": "Looking."}]}}),
                json!({"type": "assistant", "message": {"id": "m1", "role": "assistant", "content": [{"type": "tool_use", "id": "tu", "name": "Bash", "input": {"command": "ls"}}]}}),
                json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "tu", "content": "a.txt"}]}}),
                json!({"type": "assistant", "message": {"id": "m1", "role": "assistant", "content": [{"type": "text", "text": "Found it."}]}}),
            ],
        );
        assert_eq!(
            conversation_folder(&dir, id),
            Some(PathBuf::from("/w/game"))
        );
        assert_eq!(conversation_folder(&dir, "../x"), None);
        assert_eq!(conversation_folder(&dir, "11111111-0000"), None);
        let found = cli_sessions(&dir, &[], 10);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (found[0].id.as_str(), found[0].title.as_str()),
            (id, "Find the pad")
        );
        assert!(cli_sessions(&dir, &[id.to_owned()], 10).is_empty());
        let t = read_session(&dir, id).unwrap();
        assert_eq!(t.session_id.as_deref(), Some(id));
        assert_eq!(t.items.len(), 4, "{:?}", t.items);
        assert!(matches!(&t.items[0], ChatItem::User { text, .. } if text == "Find the  pad"));
        assert!(matches!(&t.items[2], ChatItem::Tool { result: Some(r), .. } if r == "a.txt"));
        assert!(matches!(&t.items[3], ChatItem::Text { text, .. } if text == "Found it."));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_where_to_branch() {
        let config = config("branch");
        let line = |kind: &str, id: &str, before: Option<&str>, text: &str| {
            json!({"type": kind, "uuid": id, "parentUuid": before, "cwd": "/w",
                "message": {"role": kind, "content": text}})
        };
        write(
            &config,
            "aaaa-1",
            &[
                line("user", "u1", None, "again"),
                json!({"type": "attachment", "uuid": "x1", "parentUuid": "u1"}),
                line("assistant", "a1", Some("x1"), "Yes."),
                json!({"type": "attachment", "uuid": "x2", "parentUuid": "a1"}),
                line(
                    "user",
                    "u2",
                    Some("x2"),
                    "again\n\n<studio-context>\nx\n</studio-context>",
                ),
                line("assistant", "a2", Some("u2"), "Yes."),
            ],
        );
        let at = |text: &str, later| branch_point(&config, "aaaa-1", text, later);
        assert_eq!(at("again", 0).as_deref(), Some("a1"));
        assert_eq!(at("again", 1), None, "nothing is before it");
        assert_eq!(at("again", 2), None);
        assert_eq!(branch_point(&config, "bbbb-2", "again", 0), None);
        std::fs::remove_dir_all(&config).unwrap();
    }
}
