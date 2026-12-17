//! The Markdown preview (`web/src/contrib/markdown/markdownPreview.tsx`), as VS Code's: rendered from the editor's
//! text as you type (unsaved changes included), code blocks coloured as the editor colours code. Open Preview
//! (Ctrl+Shift+V), Open Preview to the Side (the button on a Markdown file's tab bar), Show Source.

use std::{path::PathBuf, rc::Rc};

use gpui_kit::{
    App, AppContext, Context, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::files;
use crate::{
    base::icons,
    platform::{
        commands::{self, Command},
        contributions::{self, EditorInput, EditorInstance, EditorTitleAction},
        keybindings,
    },
    theme, workbench,
};

pub const MARKDOWN_PREVIEW: &str = "markdown.preview";
const EXTENSIONS: [&str; 5] = ["md", "markdown", "mdown", "mkd", "mdx"];

pub fn is_markdown(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_lowercase().as_str()))
}

fn preview_input(path: &str) -> EditorInput {
    let name = std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    EditorInput {
        type_id: MARKDOWN_PREVIEW,
        resource: path.to_owned().into(),
        title: format!("Preview {name}").into(),
        icon: icons::OPEN_PREVIEW,
        description: None,
    }
}

/// The Markdown file a command is for: the one given, else the active editor's (its source or its preview).
fn markdown_file(arg: Option<SharedString>, cx: &App) -> Option<String> {
    if let Some(a) = arg.filter(|a| is_markdown(a)) {
        return Some(a.to_string());
    }
    workbench::read(cx, |wb, _| {
        let e = wb.active_editor()?;
        let r = e.input.resource.to_string();
        (is_markdown(&r)
            && (e.input.type_id == files::TEXT_EDITOR || e.input.type_id == MARKDOWN_PREVIEW))
            .then_some(r)
    })
    .flatten()
}

/// The file's text: an open editor's (unsaved changes included), else what is on disk.
fn text_of(path: &str, cx: &App) -> String {
    let open = workbench::read(cx, |wb, cx| {
        wb.all_editors()
            .filter(|e| e.input.type_id == files::TEXT_EDITOR && e.input.resource.as_ref() == path)
            .find_map(|e| {
                e.instance
                    .view
                    .clone()
                    .downcast::<files::TextFileEditor>()
                    .ok()
            })
            .map(|ed| ed.read(cx).state.read(cx).value().to_string())
    })
    .flatten();
    open.unwrap_or_else(|| std::fs::read_to_string(path).unwrap_or_default())
}

pub struct MarkdownPreview {
    focus: FocusHandle,
    path: PathBuf,
}

impl Focusable for MarkdownPreview {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MarkdownPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let path = self.path.display().to_string();
        let text = text_of(&path, cx);
        div()
            .id("markdown-preview")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .bg(theme::editor_bg())
            .text_color(theme::foreground())
            .child(
                div()
                    .max_w(px(900.))
                    .mx_auto()
                    .px(px(26.))
                    .py(px(16.))
                    .child(
                        gpui_kit::base::text::TextView::markdown(
                            gpui_kit::ElementId::Name(format!("md-{path}").into()),
                            text,
                        )
                        .selectable(true)
                        .shared_code_block_highlighter(super::chat::code::highlighter(cx))
                        .text_size(px(14.)),
                    ),
            )
    }
}

pub fn activate(cx: &mut App) {
    contributions::register_editor_type(cx, MARKDOWN_PREVIEW, |input, _, cx| {
        let path = PathBuf::from(input.resource.to_string());
        let view = cx.new(|cx| {
            // Follows the source as it is edited (or changes on disk): looks a few times a second, redraws on a change.
            let watched = path.display().to_string();
            cx.spawn(async move |this, cx| {
                let mut last = String::new();
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(300))
                        .await;
                    let Ok(text) = this.update(cx, |_, cx| text_of(&watched, cx)) else {
                        return;
                    };
                    if text != last {
                        last = text;
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            return;
                        }
                    }
                }
            })
            .detach();
            MarkdownPreview {
                focus: cx.focus_handle(),
                path,
            }
        });
        let mut instance = EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    let enabled = |cx: &App| markdown_file(None, cx).is_some();
    commands::register(
        cx,
        Command::with_arg("markdown.showPreview", "Open Preview", |arg, window, cx| {
            if let Some(p) = markdown_file(arg, cx) {
                workbench::editors::open_editor(preview_input(&p), true, window, cx);
            }
        })
        .category("Markdown")
        .enabled(enabled),
    );
    commands::register(
        cx,
        Command::with_arg(
            "markdown.showPreviewToSide",
            "Open Preview to the Side",
            |arg, window, cx| {
                if let Some(p) = markdown_file(arg, cx) {
                    workbench::editors::open_to_side(preview_input(&p), window, cx);
                }
            },
        )
        .category("Markdown")
        .enabled(enabled),
    );
    commands::register(
        cx,
        Command::with_arg("markdown.showSource", "Show Source", |arg, window, cx| {
            if let Some(p) = markdown_file(arg, cx) {
                files::open_as_text(std::path::Path::new(&p), window, cx);
            }
        })
        .category("Markdown")
        .enabled(enabled),
    );
    keybindings::register(cx, "ctrl+shift+v", "markdown.showPreview");
    keybindings::register(cx, "ctrl+k v", "markdown.showPreviewToSide");
    contributions::register_editor_title_action(
        cx,
        EditorTitleAction {
            command: "markdown.showPreviewToSide",
            icon: icons::OPEN_PREVIEW,
            title: "Open Preview to the Side",
            when: Rc::new(|input| {
                input.type_id == files::TEXT_EDITOR && is_markdown(&input.resource)
            }),
        },
    );
    contributions::register_editor_title_action(
        cx,
        EditorTitleAction {
            command: "markdown.showSource",
            icon: icons::GO_TO_FILE,
            title: "Show Source",
            when: Rc::new(|input| input.type_id == MARKDOWN_PREVIEW),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_markdown_files() {
        assert!(is_markdown("C:\\a\\README.md"));
        assert!(is_markdown("notes.MARKDOWN"));
        assert!(!is_markdown("main.rs"));
    }
}
