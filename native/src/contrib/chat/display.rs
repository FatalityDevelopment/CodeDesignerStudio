//! How a tool call reads in the chat (`web/src/contrib/chat/toolDisplay.ts`): an icon, a verb and what it acted
//! on ("Ran `npm test`", "Edited files.ts"), the way VS Code's chat summarises tool calls.

use serde_json::Value;

use crate::base::icons::{self, Glyph};

pub struct ToolDisplay {
    pub icon: Glyph,
    pub verb: String,
    /// The file, command, pattern or URL, shortened for the card's title.
    pub target: Option<String>,
}

fn base(path: &str) -> String {
    path.rsplit(['\\', '/']).next().unwrap_or(path).to_owned()
}

fn first_line(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default();
    if line.chars().count() > 80 {
        format!("{}…", line.chars().take(79).collect::<String>())
    } else {
        line.to_owned()
    }
}

pub fn describe_tool(name: &str, input: &Value) -> ToolDisplay {
    let s = |k: &str| input.get(k).and_then(Value::as_str).map(str::to_owned);
    let path = s("file_path")
        .or_else(|| s("notebook_path"))
        .or_else(|| s("path"));
    let d = |icon: Glyph, verb: &str, target: Option<String>| ToolDisplay {
        icon,
        verb: verb.to_owned(),
        target,
    };
    match name {
        "Read" => d(icons::FILE, "Read", path.as_deref().map(base)),
        "Write" => d(icons::NEW_FILE, "Wrote", path.as_deref().map(base)),
        "Edit" | "MultiEdit" | "NotebookEdit" => {
            d(icons::EDIT, "Edited", path.as_deref().map(base))
        }
        "Bash" | "PowerShell" => d(
            icons::TERMINAL,
            "Ran",
            s("command").as_deref().map(first_line),
        ),
        "Grep" => d(icons::SEARCH, "Searched for", s("pattern")),
        "Glob" => d(icons::SEARCH, "Found files matching", s("pattern")),
        "WebFetch" => d(icons::GLOBE, "Fetched", s("url")),
        "WebSearch" => d(icons::GLOBE, "Searched the web for", s("query")),
        "Task" | "Agent" => d(icons::HUBOT, "Delegated", s("description")),
        "TodoWrite" => d(icons::CHECKLIST, "Updated the plan", None),
        _ => match name
            .strip_prefix("mcp__")
            .and_then(|rest| rest.split_once("__"))
        {
            Some((server, tool)) => d(icons::PLUG, &format!("{server}:"), Some(tool.to_owned())),
            None => d(icons::TOOLS, name, None),
        },
    }
}

/// The question an approval asks: "Allow Claude to run npm test?"
pub fn permission_question(who: &str, name: &str, input: &Value) -> String {
    if let Some((server, tool)) = super::look::mcp_parts(name) {
        return format!("Allow {who} to use {tool} ({server})?");
    }
    let d = describe_tool(name, input);
    let verb = match d.verb.as_str() {
        "Ran" => "run".to_owned(),
        "Edited" => "edit".to_owned(),
        "Wrote" => "write".to_owned(),
        "Read" => "read".to_owned(),
        "Fetched" => "fetch".to_owned(),
        _ => format!("use {name} on"),
    };
    match d.target {
        Some(t) => format!("Allow {who} to {verb} {t}?"),
        None => format!("Allow {who} to use {name}?"),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    Same,
    Removed,
    Added,
    /// Unchanged lines left out.
    Gap,
}

pub type Diff = Vec<(DiffKind, String)>;

/// Unchanged lines shown around a change.
const CONTEXT: usize = 3;

/// What changed between two texts, line by line, with a few unchanged lines around each change.
fn diff(old: &str, new: &str) -> Diff {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut all: Vec<(DiffKind, &str)> = a[..head].iter().map(|l| (DiffKind::Same, *l)).collect();
    // The longest common lines of the middle, unless it is so large that comparing it would hold the window up.
    let (n, m) = (ma.len(), mb.len());
    let common = if n * m <= 250_000 { m + 1 } else { 0 };
    let mut best = vec![0u32; (n + 1) * common];
    if common > 0 {
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                best[i * common + j] = if ma[i] == mb[j] {
                    best[(i + 1) * common + j + 1] + 1
                } else {
                    best[(i + 1) * common + j].max(best[i * common + j + 1])
                };
            }
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < n || j < m {
        if common > 0 && i < n && j < m && ma[i] == mb[j] {
            all.push((DiffKind::Same, ma[i]));
            i += 1;
            j += 1;
        } else if i < n
            && (common == 0 || j == m || best[(i + 1) * common + j] >= best[i * common + j + 1])
        {
            all.push((DiffKind::Removed, ma[i]));
            i += 1;
        } else {
            all.push((DiffKind::Added, mb[j]));
            j += 1;
        }
    }
    all.extend(a[a.len() - tail..].iter().map(|l| (DiffKind::Same, *l)));

    let mut keep = vec![false; all.len()];
    for (i, _) in all
        .iter()
        .enumerate()
        .filter(|(_, l)| l.0 != DiffKind::Same)
    {
        let end = (i + CONTEXT + 1).min(all.len());
        keep[i.saturating_sub(CONTEXT)..end].fill(true);
    }
    let mut out: Diff = Vec::new();
    for ((kind, text), keep) in all.into_iter().zip(keep) {
        if keep {
            out.push((kind, text.to_owned()));
        } else if out.last().is_none_or(|l| l.0 != DiffKind::Gap) {
            out.push((DiffKind::Gap, String::new()));
        }
    }
    out
}

/// What an Edit call changes, or the text a Write call writes (all added). None for any other call.
pub fn edit_diff(input: &Value) -> Option<Diff> {
    let s = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let one = |v: &Value| diff(&s(v, "old_string"), &s(v, "new_string"));
    if input.get("old_string").is_some() || input.get("new_string").is_some() {
        return Some(one(input));
    }
    if let Some(edits) = input.get("edits").and_then(Value::as_array) {
        return Some(edits.iter().flat_map(one).collect());
    }
    // A Write: other tools have a `content` too, but no file it goes to.
    input.get("file_path")?;
    let content = input.get("content")?.as_str()?;
    Some(
        content
            .lines()
            .map(|l| (DiffKind::Added, l.to_owned()))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn reads_tool_calls_as_the_web_build() {
        let d = describe_tool("Bash", &json!({"command": "npm test\nmore"}));
        assert_eq!(
            (d.verb.as_str(), d.target.as_deref()),
            ("Ran", Some("npm test"))
        );
        assert_eq!(
            describe_tool("Edit", &json!({"file_path": "C:\\a\\b.rs"}))
                .target
                .as_deref(),
            Some("b.rs")
        );
        let mcp = describe_tool("mcp__studio__ui_click", &json!({}));
        assert_eq!(
            (mcp.verb.as_str(), mcp.target.as_deref()),
            ("studio:", Some("ui_click"))
        );
        assert_eq!(
            permission_question("Claude", "Bash", &json!({"command": "ls"})),
            "Allow Claude to run ls?"
        );
        assert_eq!(
            permission_question("ChatGPT", "mcp__studio__cheat_apply", &json!({})),
            "Allow ChatGPT to use cheat_apply (studio)?"
        );
        assert_eq!(
            permission_question("Claude", "WebSearch", &json!({"query": "x"})),
            "Allow Claude to use WebSearch on x?"
        );
        assert_eq!(
            edit_diff(&json!({"old_string": "a", "new_string": "b\nc"})),
            Some(vec![
                (DiffKind::Removed, "a".into()),
                (DiffKind::Added, "b".into()),
                (DiffKind::Added, "c".into())
            ])
        );
    }

    #[test]
    fn a_diff_shows_only_what_changed_and_the_lines_around_it() {
        let old: Vec<String> = (0..20).map(|i| format!("line {i}")).collect();
        let mut new = old.clone();
        new[10] = "changed".into();
        let text: Vec<String> = diff(&old.join("\n"), &new.join("\n"))
            .into_iter()
            .map(|(k, t)| format!("{k:?} {t}"))
            .collect();
        assert_eq!(
            text,
            [
                "Gap ",
                "Same line 7",
                "Same line 8",
                "Same line 9",
                "Removed line 10",
                "Added changed",
                "Same line 11",
                "Same line 12",
                "Same line 13",
                "Gap "
            ]
        );
        // A line put between two others leaves both as they were.
        let kinds: Vec<DiffKind> = diff("a\nb", "a\nx\nb").into_iter().map(|l| l.0).collect();
        assert_eq!(kinds, [DiffKind::Same, DiffKind::Added, DiffKind::Same]);
        assert!(diff("same", "same").iter().all(|l| l.0 == DiffKind::Gap));
        // Another tool's `content` is not a file written.
        assert_eq!(edit_diff(&json!({"content": "hello"})), None);
    }
}
