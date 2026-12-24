//! What the user always allows Claude in a project (Always in This Project on an approval). It is kept with the
//! user's own state, never in the project: a folder one opens cannot allow anything by itself. A command is allowed
//! exactly as it was, a web fetch by its host, and a file tool only for files inside the project.

use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use crate::base::storage;

const KEY: &str = "chat.allowedInProjects";
/// Tools that take the file or folder they work on.
const FILE_TOOLS: [&str; 8] = [
    "Read",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "Glob",
    "Grep",
    "LS",
];
/// What decides how Claude, Codex, Gemini or git runs: changes to it are asked about each time.
const GUARDED: [&str; 9] = [
    ".git",
    ".claude",
    ".mcp.json",
    "CLAUDE.md",
    ".codex",
    ".agents",
    "AGENTS.md",
    ".gemini",
    "GEMINI.md",
];

/// `path` with its links followed as far as it exists.
fn real(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path;
    loop {
        if let Ok(found) = std::fs::canonicalize(at) {
            return rest.iter().rev().fold(found, |p, r| p.join(r));
        }
        match (at.parent(), at.file_name()) {
            (Some(up), Some(name)) => {
                rest.push(name.to_owned());
                at = up;
            }
            _ => return path.to_owned(),
        }
    }
}

/// Whether a file is inside the project and none of those asked about each time.
fn inside(path: &str, project: &Path) -> bool {
    let path = project.join(path);
    if path.components().any(|c| c == Component::ParentDir) {
        return false;
    }
    let (path, project) = (real(&path), real(project));
    path.strip_prefix(&project).is_ok_and(|rest| {
        !rest.components().any(|c| {
            let part = c.as_os_str().to_string_lossy();
            GUARDED.iter().any(|g| part.eq_ignore_ascii_case(g))
        })
    })
}

/// What allowing this call in `project` covers; None when it can only be allowed as it comes.
pub fn key(tool: &str, input: &Value, project: &Path) -> Option<String> {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    if tool == "Bash" || tool == "PowerShell" {
        let command = s("command").filter(|c| !c.trim().is_empty())?;
        // Outside the sandbox it is another thing than the same command in it.
        return (input.get("dangerouslyDisableSandbox") != Some(&Value::Bool(true)))
            .then(|| format!("{tool}:{command}"));
    }
    if tool == "WebFetch" {
        let rest = s("url")?.split_once("://")?.1;
        let host = rest.split(['/', '?', '#']).next()?;
        // `https://good@evil/` goes to evil.
        return (!host.is_empty() && !host.contains(['@', '\\']))
            .then(|| format!("{tool}:{}", host.to_ascii_lowercase()));
    }
    if FILE_TOOLS.contains(&tool)
        && let Some(path) = ["file_path", "notebook_path", "path"]
            .into_iter()
            .find_map(s)
        && !inside(path, project)
    {
        return None;
    }
    (!matches!(tool, "ExitPlanMode" | "AskUserQuestion")).then(|| tool.to_owned())
}

fn all() -> serde_json::Map<String, Value> {
    match storage::get(KEY) {
        Some(Value::Object(m)) => m,
        _ => Default::default(),
    }
}

fn name(project: &Path) -> String {
    let name = real(project).to_string_lossy().into_owned();
    if cfg!(windows) {
        name.to_lowercase()
    } else {
        name
    }
}

/// What is allowed in a project, in the order it was.
pub fn list(project: &Path) -> Vec<String> {
    all()
        .get(&name(project))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

pub fn has(tool: &str, input: &Value, project: &Path) -> bool {
    let list = list(project);
    !list.is_empty() && key(tool, input, project).is_some_and(|k| list.contains(&k))
}

fn put(project: &Path, list: Vec<String>) {
    let mut all = all();
    if list.is_empty() {
        all.remove(&name(project));
    } else {
        all.insert(name(project), json!(list));
    }
    storage::set(KEY, Value::Object(all));
}

pub fn add(key: String, project: &Path) {
    let mut now = list(project);
    if !now.contains(&key) {
        now.push(key);
        put(project, now);
    }
}

pub fn remove(key: &str, project: &Path) {
    let mut now = list(project);
    now.retain(|k| k != key);
    put(project, now);
}

/// How a list shows it: "Bash: npm test", "Edit files in the project", "studio: cheat_apply".
pub fn title(key: &str) -> String {
    match key.split_once(':') {
        Some((tool, what)) => format!("{tool}: {what}"),
        None if FILE_TOOLS.contains(&key) => format!("{key}: files in the project"),
        None => match super::look::mcp_parts(key) {
            Some((server, tool)) => format!("{server}: {tool}"),
            None => key.to_owned(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allows_commands_exactly_and_files_only_in_the_project() {
        let project = std::env::temp_dir().join(format!("cds-allowed-{}", std::process::id()));
        std::fs::create_dir_all(project.join("src")).unwrap();
        let k = |tool: &str, input: Value| key(tool, &input, &project);
        assert_eq!(
            k("Bash", json!({"command": "npm test"})).as_deref(),
            Some("Bash:npm test")
        );
        assert_eq!(
            k(
                "Bash",
                json!({"command": "npm test", "dangerouslyDisableSandbox": true})
            ),
            None
        );
        let edit = |p: &str| k("Edit", json!({ "file_path": p }));
        assert_eq!(edit("src/new.cds").as_deref(), Some("Edit"));
        let full = project.join("src/a.cds");
        assert_eq!(edit(&full.to_string_lossy()).as_deref(), Some("Edit"));
        for out in [
            "../b",
            "src/../../b",
            "/etc/passwd",
            ".git/hooks/pre-commit",
            ".claude/settings.json",
            "claude.md",
        ] {
            assert_eq!(edit(out), None, "{out}");
        }
        assert_eq!(
            k("WebFetch", json!({"url": "https://Docs.rs/gpui?x"})).as_deref(),
            Some("WebFetch:docs.rs")
        );
        assert_eq!(k("WebFetch", json!({"url": "https://docs.rs@evil/"})), None);
        assert_eq!(
            k("mcp__studio__cheat_apply", json!({"name": "a"})).as_deref(),
            Some("mcp__studio__cheat_apply")
        );
        assert_eq!(title("mcp__studio__cheat_apply"), "studio: cheat_apply");
        std::fs::remove_dir_all(&project).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_outside() {
        let root = std::env::temp_dir().join(format!("cds-allowed-link-{}", std::process::id()));
        std::fs::create_dir_all(root.join("project")).unwrap();
        std::fs::create_dir_all(root.join("else")).unwrap();
        let link = root.join("project/link");
        let _ = std::os::unix::fs::symlink(root.join("else"), &link);
        let input = json!({"file_path": "link/new.txt"});
        assert_eq!(key("Write", &input, &root.join("project")), None);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
