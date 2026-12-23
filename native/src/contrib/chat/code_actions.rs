//! Asking Claude about code from the editor (`web/src/contrib/chat/chatContext.ts`), as VS Code's editor chat
//! actions: Ask Claude about This Code (Ctrl+I, a question typed at the top), Explain, Fix, Write Tests, Add
//! Documentation and Review (each a prompt sent with the code), and Add Selection / Add File to Chat (into the
//! message being written). The code goes as the selection's text with its file and lines, or as the file's path
//! when nothing is selected (Claude reads it). A busy chat gets the prompt in its input instead, to send after.

use gpui_kit::{App, Window};

use super::{Chat, options, session, show};
use crate::{
    contrib::files,
    platform::{
        commands::{self, Command},
        keybindings, output,
    },
    workbench::quick_input,
};

/// The editor actions: id, title and the prompt each sends.
pub const CODE_ACTIONS: [(&str, &str, &str); 5] = [
    (
        "chat.code.explain",
        "Explain",
        "Explain what this code does.",
    ),
    (
        "chat.code.fix",
        "Fix",
        "Find and fix the bugs in this code.",
    ),
    (
        "chat.code.tests",
        "Write Tests",
        "Write tests for this code, following the project's existing tests.",
    ),
    (
        "chat.code.docs",
        "Add Documentation",
        "Add documentation comments to this code, in the project's style.",
    ),
    (
        "chat.code.review",
        "Review",
        "Review this code for bugs, unclear parts and missing edge cases. Do not change anything yet.",
    ),
];

/// The code a prompt is about: the selection with its file and lines, else the file.
#[derive(Clone, Debug, PartialEq)]
pub enum CodeContext {
    Selection {
        path: String,
        first_line: usize,
        last_line: usize,
        language: String,
        text: String,
    },
    File {
        path: String,
    },
}

impl CodeContext {
    /// How it goes into the message: a fenced block under its file and lines, or the file to read.
    pub fn block(&self) -> String {
        match self {
            CodeContext::Selection {
                path,
                first_line,
                last_line,
                language,
                text,
            } => {
                let fence = if text.contains("```") { "````" } else { "```" };
                let lines = if first_line == last_line {
                    format!("line {first_line}")
                } else {
                    format!("lines {first_line}-{last_line}")
                };
                format!(
                    "{path} ({lines}):\n{fence}{language}\n{}\n{fence}",
                    text.trim_end_matches('\n')
                )
            }
            CodeContext::File { path } => format!("The file {path}."),
        }
    }

    pub fn label(&self) -> String {
        let name = |p: &str| {
            std::path::Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.to_owned())
        };
        match self {
            CodeContext::Selection {
                path,
                first_line,
                last_line,
                ..
            } => format!("{}:{first_line}-{last_line}", name(path)),
            CodeContext::File { path } => name(path),
        }
    }
}

/// The message: the prompt, then the code it is about.
pub fn compose(prompt: &str, context: &CodeContext) -> String {
    format!("{prompt}\n\n{}", context.block())
}

/// The selection in the active text editor (None when nothing is selected), else its whole file; None without a
/// text editor.
fn active_code(cx: &App) -> Option<CodeContext> {
    let editor = files::active_text_editor(cx)?;
    let e = editor.read(cx);
    let path = e
        .path
        .as_ref()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| e.resource.to_string());
    let state = e.state.read(cx);
    let range = state.selected_range();
    if range.is_empty() {
        return Some(CodeContext::File { path });
    }
    let text = state.value().to_string();
    // Blank lines at the selection's edges (a selection started at the end of a line) are left out.
    let selected = &text[range.clone()];
    let skipped = selected.len() - selected.trim_start_matches(['\n', '\r']).len();
    let start = range.start + skipped;
    let body = selected.trim_matches(['\n', '\r']);
    if body.trim().is_empty() {
        return Some(CodeContext::File { path });
    }
    let first_line = text[..start].matches('\n').count() + 1;
    let last_line = first_line + body.matches('\n').count();
    Some(CodeContext::Selection {
        path,
        first_line,
        last_line,
        language: e.language.to_owned(),
        text: body.to_owned(),
    })
}

/// The editor in front, for the context sent with each message: its title, and the open file with what is
/// selected in it.
pub(super) fn editor_context(cx: &App) -> Option<String> {
    let title = crate::workbench::read(cx, |wb, _| {
        wb.groups
            .get(wb.active_group)
            .and_then(|g| g.active_editor())
            .map(|e| e.input.title.to_string())
    })
    .flatten()?;
    let mut line = format!("Editor in front: {title}");
    match active_code(cx) {
        Some(CodeContext::Selection {
            path,
            first_line,
            last_line,
            ..
        }) => line.push_str(&format!(
            " ({path}, lines {first_line}-{last_line} selected)"
        )),
        Some(CodeContext::File { path }) => line.push_str(&format!(" ({path})")),
        None => {}
    }
    Some(line)
}

/// Puts `text` at the end of the chat's input (the side bar's).
pub(super) fn put_in_input(text: &str, window: &mut Window, cx: &mut App) {
    show(window, cx);
    let Some(view) = cx.try_global::<Chat>().and_then(|c| c.view.clone()) else {
        return;
    };
    let input = view.read(cx).input.clone();
    let now = input.read(cx).value().to_string();
    let next = if now.trim().is_empty() {
        text.to_owned()
    } else {
        format!("{}\n\n{text}", now.trim_end())
    };
    input.update(cx, |s, cx| {
        s.set_value(next, window, cx);
        s.focus(window, cx);
    });
}

/// Sends `prompt` with the editor's code, or (a busy chat) puts it in the input to send after.
pub fn ask_about_code(prompt: &str, window: &mut Window, cx: &mut App) {
    let Some(context) = active_code(cx) else {
        output::log(cx, "Open a file first.");
        return;
    };
    let message = compose(prompt, &context);
    let chat = session(cx);
    if chat.read(cx).busy {
        put_in_input(&message, window, cx);
        return;
    }
    show(window, cx);
    let options = options(cx);
    crate::base::storage::set("chat.active", chat.read(cx).id.as_str());
    chat.update(cx, |s, cx| s.send(message, Vec::new(), options, cx));
}

/// Ctrl+I in an editor: a question about the selection (or file), typed at the top.
fn inline_ask(window: &mut Window, cx: &mut App) {
    let Some(context) = active_code(cx) else {
        show(window, cx);
        return;
    };
    quick_input::prompt(
        format!(
            "Ask Claude about {} (e.g. \"make this faster\", \"why does this crash?\")",
            context.label()
        ),
        |question, window, cx| {
            let q = question.trim();
            if !q.is_empty() {
                ask_about_code(q, window, cx);
            }
        },
        window,
        cx,
    );
}

/// "Explain This Code", "Write Tests for This Code".
fn command_title(action: &str) -> String {
    let joined = if action.contains(' ') { " for" } else { "" };
    format!("{action}{joined} This Code")
}

pub fn activate(cx: &mut App) {
    let has_code = |cx: &App| active_code(cx).is_some();
    commands::register(
        cx,
        Command::new(
            "chat.inlineAsk",
            "Ask Claude about This Code...",
            inline_ask,
        )
        .category("Chat")
        .enabled(has_code),
    );
    keybindings::register(cx, "ctrl+i", "chat.inlineAsk");
    for (id, title, prompt) in CODE_ACTIONS {
        commands::register(
            cx,
            Command::new(id, command_title(title), move |window, cx| {
                ask_about_code(prompt, window, cx)
            })
            .category("Claude")
            .enabled(has_code),
        );
    }
    let attach_selection = |window: &mut Window, cx: &mut App| match active_code(cx) {
        Some(c @ CodeContext::Selection { .. }) => put_in_input(&c.block(), window, cx),
        _ => output::log(cx, "Select some code in an editor first."),
    };
    commands::register(
        cx,
        Command::new(
            "workbench.action.chat.attachSelection",
            "Add Selection to Chat",
            attach_selection,
        )
        .category("Chat")
        .enabled(has_code),
    );
    commands::register(
        cx,
        Command::new(
            "chat.attachSelection",
            "Claude: Add Selection to Chat",
            attach_selection,
        )
        .category("Chat")
        .enabled(has_code)
        .hidden(),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.chat.attachFile",
            "Add File to Chat...",
            |window, cx| match active_code(cx) {
                Some(c) => {
                    let path = match c {
                        CodeContext::Selection { path, .. } | CodeContext::File { path } => path,
                    };
                    put_in_input(&format!("The file {path}."), window, cx)
                }
                None => output::log(cx, "Open a file first."),
            },
        )
        .category("Chat")
        .enabled(has_code),
    );
    commands::register(
        cx,
        Command::new("workbench.action.chat.show", "Show Chat", show)
            .category("Chat")
            .hidden(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_the_selection_with_its_file_and_lines() {
        let c = CodeContext::Selection {
            path: "C:\\p\\main.cds".into(),
            first_line: 3,
            last_line: 4,
            language: "cds".into(),
            text: "nop\njr ra\n".into(),
        };
        assert_eq!(
            compose("Explain what this code does.", &c),
            "Explain what this code does.\n\nC:\\p\\main.cds (lines 3-4):\n```cds\nnop\njr ra\n```"
        );
        assert_eq!(c.label(), "main.cds:3-4");
        let f = CodeContext::File {
            path: "a.rs".into(),
        };
        assert_eq!(compose("Review", &f), "Review\n\nThe file a.rs.");
    }

    #[test]
    fn names_its_commands() {
        assert_eq!(command_title("Explain"), "Explain This Code");
        assert_eq!(command_title("Write Tests"), "Write Tests for This Code");
    }
}
