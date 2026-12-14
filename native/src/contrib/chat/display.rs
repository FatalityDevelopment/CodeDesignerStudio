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
pub fn permission_question(name: &str, input: &Value) -> String {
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
        Some(t) => format!("Allow Claude to {verb} {t}?"),
        None => format!("Allow Claude to use {name}?"),
    }
}

/// An Edit call's old and new text, line by line (false: removed, true: added); a Write's content as added.
pub fn edit_diff(input: &Value) -> Option<Vec<(bool, String)>> {
    let lines = |v: Option<&Value>, added: bool| -> Vec<(bool, String)> {
        v.and_then(Value::as_str)
            .map(|t| t.lines().map(|l| (added, l.to_owned())).collect())
            .unwrap_or_default()
    };
    if input.get("old_string").is_some() || input.get("new_string").is_some() {
        return Some(
            [
                lines(input.get("old_string"), false),
                lines(input.get("new_string"), true),
            ]
            .concat(),
        );
    }
    if let Some(edits) = input.get("edits").and_then(Value::as_array) {
        return Some(
            edits
                .iter()
                .flat_map(|e| {
                    [
                        lines(e.get("old_string"), false),
                        lines(e.get("new_string"), true),
                    ]
                    .concat()
                })
                .collect(),
        );
    }
    input
        .get("content")
        .and_then(Value::as_str)
        .map(|_| lines(input.get("content"), true))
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
            permission_question("Bash", &json!({"command": "ls"})),
            "Allow Claude to run ls?"
        );
        assert_eq!(
            permission_question("WebSearch", &json!({"query": "x"})),
            "Allow Claude to use WebSearch on x?"
        );
        assert_eq!(
            edit_diff(&json!({"old_string": "a", "new_string": "b\nc"})),
            Some(vec![
                (false, "a".into()),
                (true, "b".into()),
                (true, "c".into())
            ])
        );
    }
}
