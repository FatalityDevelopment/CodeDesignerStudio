//! What the chat's input suggests as you type (`web/src/contrib/chat/chatInput.tsx`'s SlashSuggestions, and @
//! mentions): after / at the start, Claude Code's skills and commands; after @, files of the open folder and what
//! Studio's features offer (labels, cheats). Tab or a click puts the first (or the clicked) one in.

use std::path::Path;

use serde_json::Value;

use crate::platform::ai_tools::Mention;

#[derive(Clone, Debug, PartialEq)]
pub enum Typing {
    /// `/name` at the start: what follows the /.
    Slash(String),
    /// `@word` at the end: what follows the @.
    Mention(String),
}

/// What is being typed that has suggestions.
pub fn typing(text: &str) -> Option<Typing> {
    if let Some(rest) = text.strip_prefix('/')
        && rest
            .chars()
            .all(|c| c.is_alphanumeric() || "-_:".contains(c))
    {
        return Some(Typing::Slash(rest.to_owned()));
    }
    let last = text.rsplit(char::is_whitespace).next()?;
    let query = last.strip_prefix('@')?;
    (!query.contains('@')).then(|| Typing::Mention(query.to_owned()))
}

/// The text with a suggestion in place of what was typed for it.
pub fn apply(text: &str, insert: &str) -> String {
    match typing(text) {
        Some(Typing::Slash(_)) => format!("{insert} "),
        Some(Typing::Mention(q)) => {
            let cut = text.len() - q.len() - 1;
            format!("{}{insert} ", &text[..cut])
        }
        None => text.to_owned(),
    }
}

/// Claude Code's skills and commands that start with `query` (its built-in ones left out, as the web build does),
/// and /compact.
pub fn commands(capabilities: Option<&Value>, query: &str) -> Vec<Mention> {
    let q = query.to_lowercase();
    let mut out: Vec<Mention> = capabilities
        .and_then(|c| c.get("commands"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("builtin").and_then(Value::as_bool) != Some(true))
        .filter_map(|c| {
            let name = c.get("name")?.as_str()?;
            name.to_lowercase().starts_with(&q).then(|| Mention {
                label: format!("/{name}"),
                detail: c
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                insert: format!("/{name}"),
            })
        })
        .collect();
    if "compact".starts_with(&q) && !out.iter().any(|m| m.insert == "/compact") {
        out.push(Mention {
            label: "/compact".into(),
            detail: "Summarise the conversation so far, to free the context".into(),
            insert: "/compact".into(),
        });
    }
    out.truncate(12);
    out
}

/// Folders a file search leaves out.
const SKIPPED: [&str; 7] = [
    "node_modules",
    "target",
    ".git",
    "dist",
    "bin",
    "obj",
    ".vs",
];

/// The folder's files (relative paths with /), at most `limit`, skipping build and package folders.
pub fn folder_files(root: &Path, limit: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let path = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !SKIPPED.contains(&name.as_str()) && !name.starts_with('.') {
                    stack.push(path);
                }
            } else if let Ok(rel) = path.strip_prefix(root) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
                if out.len() >= limit {
                    return out;
                }
            }
        }
    }
    out
}

/// Files whose path contains the query, shortest first.
pub fn file_mentions(files: &[String], query: &str) -> Vec<Mention> {
    let q = query.to_lowercase();
    let mut found: Vec<&String> = files
        .iter()
        .filter(|f| f.to_lowercase().contains(&q))
        .collect();
    found.sort_by_key(|f| f.len());
    found
        .into_iter()
        .take(6)
        .map(|f| Mention {
            label: f.rsplit('/').next().unwrap_or(f).to_owned(),
            detail: f.clone(),
            insert: f.clone(),
        })
        .collect()
}

/// Hex addresses in a line (8 digits, or 0x and up to 8), as (start, end) byte ranges, for links.
pub fn addresses(line: &str) -> Vec<(usize, usize)> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let starts_word = i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        if !starts_word {
            i += 1;
            continue;
        }
        let (digits_at, prefixed) =
            if b[i] == b'0' && b.get(i + 1).is_some_and(|c| *c == b'x' || *c == b'X') {
                (i + 2, true)
            } else {
                (i, false)
            };
        let mut j = digits_at;
        while j < b.len() && b[j].is_ascii_hexdigit() {
            j += 1;
        }
        let n = j - digits_at;
        let ends_word = j == b.len() || !(b[j].is_ascii_alphanumeric() || b[j] == b'_');
        if ends_word && ((prefixed && (4..=8).contains(&n)) || (!prefixed && n == 8)) {
            out.push((i, j));
            i = j;
        } else {
            i = j.max(i + 1);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn suggests_commands_and_mentions() {
        assert_eq!(typing("/rev"), Some(Typing::Slash("rev".into())));
        assert_eq!(typing("/review this"), None);
        assert_eq!(
            typing("look at @play"),
            Some(Typing::Mention("play".into()))
        );
        assert_eq!(typing("mail a@b"), None);
        assert_eq!(
            apply("look at @play", "FNC_Player (0x001C8A00)"),
            "look at FNC_Player (0x001C8A00) "
        );
        assert_eq!(apply("/re", "/review"), "/review ");
        let caps = json!({ "commands": [
            { "name": "review", "description": "Review it" },
            { "name": "clear", "builtin": true },
        ] });
        let c = commands(Some(&caps), "re");
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].insert, "/review");
        assert!(
            commands(None, "comp")
                .iter()
                .any(|m| m.insert == "/compact")
        );
        let files = vec!["src/main.rs".to_owned(), "src/player/player.rs".to_owned()];
        assert_eq!(
            file_mentions(&files, "PLAYER")[0].detail,
            "src/player/player.rs"
        );
    }

    #[test]
    fn finds_addresses_to_link() {
        let line = "  0044F15C  jal 0x00123450 ; FNC_A+0x14  v0=1234 x0044F15Cz";
        let found: Vec<&str> = addresses(line).iter().map(|(a, b)| &line[*a..*b]).collect();
        assert_eq!(found, vec!["0044F15C", "0x00123450"]);
    }
}
