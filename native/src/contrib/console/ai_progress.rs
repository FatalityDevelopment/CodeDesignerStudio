//! Progress notes (the old bridge's progress reports, goals and milestones): Markdown Claude keeps per game, so the
//! next chat starts where the last stopped: what was found, where, what was tried, what is next. Kept in
//! `%APPDATA%\CodeDesignerStudio\progress\<serial>\<name>.md`, where the user can read and edit them too.

use std::{fmt::Write as _, path::PathBuf};

use gpui_kit::App;
use serde_json::json;

use super::cheats;
use crate::platform::ai_tools::{self, AiTool, Risk, arg, boolean, need, object, string};

pub fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("CodeDesignerStudio")
        .join("progress")
}

/// A name safe for a file.
fn file_name(name: &str) -> String {
    let n: String = name
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_.".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    n.trim_matches('.').trim().to_owned()
}

/// The game's folder.
pub fn folder(cx: &App) -> PathBuf {
    root().join(file_name(&cheats::game_key(cx)))
}

/// The game's notes, newest first.
pub fn names(cx: &App) -> Vec<String> {
    let mut list: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(folder(cx))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            (path.extension()? == "md").then_some(())?;
            let modified = e.metadata().ok()?.modified().ok()?;
            Some((modified, path.file_stem()?.to_string_lossy().into_owned()))
        })
        .collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.0));
    list.into_iter().map(|(_, n)| n).collect()
}

fn path_of(cx: &App, name: &str) -> Result<PathBuf, String> {
    let file = file_name(name);
    if file.is_empty() {
        return Err("Give the notes a name.".into());
    }
    Ok(folder(cx).join(format!("{file}.md")))
}

pub fn register(cx: &mut App) {
    ai_tools::register(
        cx,
        AiTool::sync(
            "progress_list",
            Risk::Read,
            "The progress notes kept for the running game (newest first), from this chat and earlier ones. Read one with progress_get before starting work that may have been done before.",
            object(
                json!({ "query": string("Only notes whose name or text contains this.") }),
                &[],
            ),
            |args, cx| {
                let query = arg(args, "query").map(|q| q.to_lowercase());
                let mut out = String::new();
                for name in names(cx) {
                    let text = std::fs::read_to_string(path_of(cx, &name)?).unwrap_or_default();
                    if query.as_ref().is_some_and(|q| {
                        !name.to_lowercase().contains(q) && !text.to_lowercase().contains(q)
                    }) {
                        continue;
                    }
                    let first = text
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .unwrap_or_default();
                    let _ = writeln!(out, "{name}: {}", first.trim_start_matches('#').trim());
                }
                if out.is_empty() {
                    return Ok(format!(
                        "No progress notes for {} yet.",
                        cheats::game_key(cx)
                    ));
                }
                Ok(out)
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "progress_get",
            Risk::Read,
            "Reads one of the game's progress notes in full.",
            object(json!({ "name": string("The notes' name.") }), &["name"]),
            |args, cx| {
                let name = need(args, "name")?;
                std::fs::read_to_string(path_of(cx, &name)?)
                    .map_err(|_| format!("No notes named {name}: progress_list lists them."))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "progress_save",
            Risk::Write,
            "Keeps progress notes for the running game, as Markdown: the goal, what was found (addresses, labels, cheats made), what was tried and failed, and what is next. Save at milestones and before the chat ends. append: true adds to the notes instead of replacing them.",
            object(
                json!({
                    "name": string("The notes' name: the goal in a few words (\"Infinite ammo\")."),
                    "text": string("The Markdown."),
                    "append": boolean("Add to the end of the notes instead of replacing them."),
                }),
                &["name", "text"],
            ),
            |args, cx| {
                let name = need(args, "name")?;
                let text = need(args, "text")?;
                let path = path_of(cx, &name)?;
                std::fs::create_dir_all(folder(cx)).map_err(|e| e.to_string())?;
                let append = ai_tools::flag(args, "append") == Some(true);
                let body = match std::fs::read_to_string(&path) {
                    Ok(old) if append => format!("{}\n\n{text}\n", old.trim_end()),
                    _ => format!("{text}\n"),
                };
                std::fs::write(&path, body).map_err(|e| e.to_string())?;
                Ok(format!("Saved {} ({}).", name, path.display()))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "progress_delete",
            Risk::Write,
            "Removes progress notes that are done with.",
            object(json!({ "name": string("The notes' name.") }), &["name"]),
            |args, cx| {
                let name = need(args, "name")?;
                std::fs::remove_file(path_of(cx, &name)?)
                    .map_err(|_| format!("No notes named {name}."))?;
                Ok(format!("Removed {name}."))
            },
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_notes_safely() {
        assert_eq!(file_name(" Infinite ammo "), "Infinite ammo");
        assert_eq!(file_name("a/b:c"), "a_b_c");
        assert_eq!(file_name(".."), "");
    }
}
