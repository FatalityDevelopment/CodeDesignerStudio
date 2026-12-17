//! Files (`web/src/contrib/files/*`): the open folder, the text file editor (gpui-component's code editor, with
//! Tree-sitter highlighting), and the File / Edit / Selection / Go menu commands with VS Code's ids and keys.
//! Files are read and written directly; there is no server.

use std::{
    path::{Path, PathBuf},
    rc::Rc,
};

use gpui_kit::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, Global, InteractiveElement,
    IntoElement, ParentElement, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::input::{Editor, EditorState, InputEvent},
    div, px,
};

use crate::{
    base::{
        icons::{self, Glyph},
        storage,
    },
    platform::{
        commands::{self, Command},
        configuration,
        contributions::{self, Alignment, EditorInput, EditorInstance, StatusItem},
        keybindings,
        menus::{self, MenuEntry},
        output,
    },
    workbench::{self, editors},
};

pub const TEXT_EDITOR: &str = "workbench.editors.files.textFileEditor";

// ── Workspace ────────────────────────────────────────────────────────────────

#[derive(Default)]
pub struct Workspace {
    pub folder: Option<PathBuf>,
    untitled_counter: usize,
    /// The text untitled editors start with (New Text File given some), by resource, until they open.
    untitled_text: std::collections::HashMap<SharedString, String>,
}

impl Global for Workspace {}

pub fn folder(cx: &App) -> Option<PathBuf> {
    cx.try_global::<Workspace>().and_then(|w| w.folder.clone())
}

/// The open folder's name (the command center and the Explorer show it).
pub fn workspace_name(cx: &App) -> Option<SharedString> {
    let folder = folder(cx)?;
    Some(
        folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| folder.display().to_string())
            .into(),
    )
}

pub fn open_folder(path: PathBuf, cx: &mut App) {
    storage::set("workspace.folder", path.display().to_string());
    output::log(cx, format!("Opened folder {}", path.display()));
    cx.default_global::<Workspace>().folder = Some(path.clone());
    super::explorer::set_root(Some(path), cx);
    cx.refresh_windows();
}

pub fn close_folder(window: &mut Window, cx: &mut App) {
    storage::set("workspace.folder", serde_json::Value::Null);
    cx.default_global::<Workspace>().folder = None;
    super::explorer::set_root(None, cx);
    editors::close_all_editors(window, cx);
    cx.refresh_windows();
}

// ── Inputs ───────────────────────────────────────────────────────────────────

fn file_icon(path: &Path) -> Glyph {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some(
            "rs" | "c" | "h" | "cpp" | "hpp" | "cc" | "js" | "ts" | "tsx" | "jsx" | "py" | "cds"
            | "asm" | "s" | "json" | "toml" | "yaml" | "yml" | "html" | "css" | "sh" | "ps1",
        ) => icons::FILE_CODE,
        _ => icons::FILE,
    }
}

/// The input for a file on disk. The resource is the full path; the description is its folder relative to the
/// workspace (as Open Editors shows it).
pub fn file_input(path: &Path, cx: &App) -> EditorInput {
    let title = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let description = path.parent().map(|parent| {
        match folder(cx).and_then(|f| parent.strip_prefix(&f).ok().map(Path::to_path_buf)) {
            Some(rel) => rel.display().to_string(),
            None => parent.display().to_string(),
        }
    });
    EditorInput {
        type_id: TEXT_EDITOR,
        resource: path.display().to_string().into(),
        title: title.into(),
        icon: file_icon(path),
        description: description.filter(|d| !d.is_empty()).map(Into::into),
    }
}

pub fn open_file(path: &Path, pinned: bool, window: &mut Window, cx: &mut App) {
    let input = contributions::file_editor(cx, path).unwrap_or_else(|| file_input(path, cx));
    editors::open_editor(input, pinned, window, cx);
}

/// Opens a file in the text editor even when a feature has an editor of its own for it (Edit as JSON).
pub fn open_as_text(path: &Path, window: &mut Window, cx: &mut App) {
    editors::open_editor(file_input(path, cx), true, window, cx);
}

/// Tree-sitter language for a file, by extension (`plaintext` when none fits).
fn language_for(path: Option<&Path>) -> &'static str {
    let ext = path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("rs") => "rust",
        Some("json" | "jsonc") => "json",
        Some("js" | "mjs" | "cjs" | "jsx") => "javascript",
        Some("ts" | "mts" | "cts") => "typescript",
        Some("tsx") => "tsx",
        Some("toml") => "toml",
        Some("md" | "markdown") => "markdown",
        Some("c" | "h") => "c",
        Some("cpp" | "cc" | "cxx" | "hpp" | "hh") => "cpp",
        Some("py") => "python",
        Some("yaml" | "yml") => "yaml",
        Some("html" | "htm") => "html",
        Some("css") => "css",
        Some("sh" | "bash") => "bash",
        _ => "plaintext",
    }
}

fn language_label(language: &str) -> &'static str {
    match language {
        "rust" => "Rust",
        "json" => "JSON",
        "javascript" => "JavaScript",
        "typescript" => "TypeScript",
        "tsx" => "TypeScript JSX",
        "toml" => "TOML",
        "markdown" => "Markdown",
        "c" => "C",
        "cpp" => "C++",
        "python" => "Python",
        "yaml" => "YAML",
        "html" => "HTML",
        "css" => "CSS",
        "bash" => "Shell Script",
        _ => "Plain Text",
    }
}

// ── Text file editor ─────────────────────────────────────────────────────────

fn word_wrap(cx: &App) -> bool {
    configuration::get_string(cx, "editor.wordWrap") == "on"
}

/// What the editor settings ask of a text editor: tab size, line numbers, folding.
#[derive(Clone, Copy, Debug, PartialEq)]
struct EditorOptions {
    tab_size: usize,
    line_numbers: bool,
    folding: bool,
}

fn editor_options(cx: &App) -> EditorOptions {
    EditorOptions {
        tab_size: configuration::get_f64(cx, "editor.tabSize").clamp(1., 16.) as usize,
        line_numbers: configuration::get_string(cx, "editor.lineNumbers") != "off",
        folding: configuration::get_bool(cx, "editor.folding"),
    }
}

pub struct TextFileEditor {
    /// None for an untitled file until Save As gives it one.
    pub path: Option<PathBuf>,
    pub resource: SharedString,
    pub state: Entity<EditorState>,
    pub language: &'static str,
    dirty: bool,
    /// The word wrap the editor has; it follows `editor.wordWrap` when drawn.
    wrap: Option<bool>,
    /// The tab size, line numbers and folding the editor has; they follow the settings when drawn.
    options: Option<EditorOptions>,
    /// A binary file's bytes, shown in the hex view until Open as Text.
    binary: Option<std::sync::Arc<Vec<u8>>>,
    error: Option<String>,
    /// A registered language's checker (Code Designer Script), run a moment after typing stops.
    check: Option<crate::platform::contributions::TextCheck>,
    checking: Option<gpui_kit::Task<()>>,
    _subscription: Subscription,
}

impl TextFileEditor {
    /// Highlights the text as `language` (Change Language Mode).
    pub fn set_language(&mut self, language: &'static str, cx: &mut Context<Self>) {
        self.language = language;
        self.state
            .update(cx, |s, cx| s.set_highlighter(language, cx));
        cx.notify();
    }

    fn new(
        path: Option<PathBuf>,
        resource: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // A NUL in the first 8000 bytes means binary, as VS Code decides: those files show in the hex view.
        let (text, binary, error) = match &path {
            Some(p) => match std::fs::read(p) {
                Ok(bytes) if bytes.iter().take(8000).any(|b| *b == 0) => {
                    (String::new(), Some(std::sync::Arc::new(bytes)), None)
                }
                Ok(bytes) => (String::from_utf8_lossy(&bytes).into_owned(), None, None),
                Err(e) => (
                    String::new(),
                    None,
                    Some(format!("Unable to open '{}': {e}", p.display())),
                ),
            },
            None => (
                cx.default_global::<Workspace>()
                    .untitled_text
                    .remove(&resource)
                    .unwrap_or_default(),
                None,
                None,
            ),
        };
        // An untitled editor that starts with text is unsaved work.
        let dirty = path.is_none() && !text.is_empty();
        let registered = path
            .as_deref()
            .and_then(|p| crate::platform::contributions::text_language(cx, p));
        let language = registered
            .as_ref()
            .map(|l| l.id)
            .unwrap_or_else(|| language_for(path.as_deref()));
        let state = cx.new(|cx| {
            let mut state = EditorState::new(window, cx)
                .language(language)
                .default_value(text);
            if let Some(l) = &registered {
                state.set_highlighter_factory(l.highlighter.clone(), cx);
            }
            state
        });
        let subscription = cx.subscribe(&state, |this: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.schedule_check(cx);
            }
            if matches!(event, InputEvent::Change) && !this.dirty {
                this.dirty = true;
                // Editing a preview tab keeps it, as in VS Code.
                let resource = this.resource.clone();
                workbench::update(cx, |wb, cx| {
                    for e in wb
                        .all_editors_mut()
                        .filter(|e| e.input.resource == resource)
                    {
                        e.pinned = true;
                    }
                    cx.notify();
                });
                cx.notify();
            }
        });
        Self {
            path,
            resource,
            state,
            language,
            dirty,
            wrap: None,
            options: None,
            binary,
            error,
            check: registered.and_then(|l| l.check.clone()),
            checking: None,
            _subscription: subscription,
        }
        .with_first_check(cx)
    }

    fn with_first_check(mut self, cx: &mut Context<Self>) -> Self {
        self.schedule_check(cx);
        self
    }

    /// Checks the text with its language's checker a moment after typing stops, and shows what it found.
    fn schedule_check(&mut self, cx: &mut Context<Self>) {
        let Some(check) = self.check.clone() else {
            return;
        };
        let path = self.path.clone();
        self.checking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(400))
                .await;
            let _ = this.update(cx, |this, cx| {
                let text = this.state.read(cx).value().to_string();
                let weak = cx.entity().downgrade();
                check(
                    text.clone(),
                    path,
                    cx,
                    Box::new(move |problems, cx| {
                        let _ = weak.update(cx, |this, cx| this.show_problems(&text, problems, cx));
                    }),
                );
            });
        }));
    }

    fn show_problems(
        &mut self,
        checked: &str,
        problems: Vec<crate::platform::contributions::TextProblem>,
        cx: &mut Context<Self>,
    ) {
        use gpui_kit::component::highlighter::{Diagnostic, DiagnosticSeverity};
        use gpui_kit::component::input::Position;
        self.state.update(cx, |state, cx| {
            // Typed on since: a newer check follows.
            if state.value() != checked {
                return;
            }
            let rope = gpui_kit::component::input::Rope::from(checked);
            let Some(set) = state.diagnostics_mut() else {
                return;
            };
            set.reset(&rope);
            for p in problems {
                set.push(
                    Diagnostic::new(
                        Position::new(p.line, p.start)
                            ..Position::new(p.line, p.end.max(p.start + 1)),
                        p.message,
                    )
                    .with_severity(if p.error {
                        DiagnosticSeverity::Error
                    } else {
                        DiagnosticSeverity::Warning
                    }),
                );
            }
            cx.notify();
        });
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    fn write(&mut self, path: &Path, cx: &mut Context<Self>) -> bool {
        let text = self.state.read(cx).value();
        match std::fs::write(path, text.as_bytes()) {
            Ok(()) => {
                self.dirty = false;
                cx.notify();
                true
            }
            Err(e) => {
                output::log(
                    cx,
                    format!("[error] Failed to save '{}': {e}", path.display()),
                );
                false
            }
        }
    }

    pub fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        if let Ok(text) = std::fs::read_to_string(&path) {
            self.state.update(cx, |s, cx| s.set_value(text, window, cx));
            self.dirty = false;
            cx.notify();
        }
    }
}

impl Focusable for TextFileEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.focus_handle(cx)
    }
}

impl Render for TextFileEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let wrap = word_wrap(cx);
        if self.wrap != Some(wrap) {
            self.wrap = Some(wrap);
            self.state
                .update(cx, |s, cx| s.set_soft_wrap(wrap, window, cx));
        }
        let options = editor_options(cx);
        if self.options != Some(options) {
            self.options = Some(options);
            self.state.update(cx, |s, cx| {
                s.set_tab_size(
                    gpui_kit::component::input::TabSize {
                        tab_size: options.tab_size,
                        hard_tabs: false,
                    },
                    cx,
                );
                s.set_line_number(options.line_numbers, window, cx);
                s.set_folding(options.folding, window, cx);
            });
        }
        if let Some(bytes) = self.binary.clone() {
            let notice = div()
                .h(px(28.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(20.))
                .border_b_1()
                .border_color(crate::theme::panel_border())
                .child(crate::base::icons::icon16(icons::FILE_BINARY))
                .child("This file is binary, so its bytes are shown.")
                .child(
                    div()
                        .id("open-as-text")
                        .text_color(crate::theme::text_link())
                        .hover(|s| s.underline())
                        .child("Open as Text")
                        .on_click(cx.listener(|this, _, window, cx| {
                            if let Some(bytes) = this.binary.take() {
                                let text = String::from_utf8_lossy(&bytes).into_owned();
                                this.state.update(cx, |s, cx| s.set_value(text, window, cx));
                                cx.notify();
                            }
                        })),
                );
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(notice)
                .child(div().flex_1().min_h_0().child(super::hex::hex_view(
                    SharedString::from(format!("hex-{}", self.resource)),
                    bytes,
                )))
                .into_any_element();
        }
        if let Some(error) = &self.error {
            return div()
                .size_full()
                .p(px(20.))
                .text_color(crate::theme::description_foreground())
                .child(error.clone())
                .into_any_element();
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                Editor::new(&self.state)
                    .h_full()
                    .bordered(false)
                    .appearance(false),
            )
            .into_any_element()
    }
}

/// The text editor of the active tab, when it is one.
pub fn active_text_editor(cx: &App) -> Option<Entity<TextFileEditor>> {
    workbench::read(cx, |wb, _| {
        let e = wb.active_editor()?;
        (e.input.type_id == TEXT_EDITOR)
            .then(|| e.instance.view.clone().downcast::<TextFileEditor>().ok())
            .flatten()
    })
    .flatten()
}

/// Saves `editor`; an untitled one asks where (Save As). `then` runs after a successful save.
fn save(editor: Entity<TextFileEditor>, save_as: bool, window: &mut Window, cx: &mut App) {
    let path = editor.read(cx).path.clone();
    match path {
        Some(path) if !save_as => {
            if editor.update(cx, |e, cx| e.write(&path, cx)) {
                output::log(cx, format!("Saved {}", path.display()));
                super::settings::file_saved(&path, cx);
                tell_language(&editor, &path, cx);
            }
            editors::update_title(window, cx);
        }
        current => {
            let dir = current
                .as_ref()
                .and_then(|p| p.parent().map(Path::to_path_buf))
                .or_else(|| folder(cx))
                .unwrap_or_else(|| {
                    std::env::var_os("USERPROFILE")
                        .map(PathBuf::from)
                        .unwrap_or_default()
                });
            let suggested = current
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| editor.read(cx).resource.to_string());
            let answer = crate::platform::dialogs::prompt_for_new_path(cx, &dir, Some(&suggested));
            window
                .spawn(cx, async move |cx| {
                    let Ok(Ok(Some(path))) = answer.await else {
                        return;
                    };
                    let _ = cx.update(|window, cx| {
                        let old = editor.read(cx).resource.clone();
                        let ok = editor.update(cx, |e, cx| {
                            let ok = e.write(&path, cx);
                            if ok {
                                e.path = Some(path.clone());
                                e.resource = path.display().to_string().into();
                            }
                            ok
                        });
                        if ok {
                            output::log(cx, format!("Saved {}", path.display()));
                            tell_language(&editor, &path, cx);
                            let input = file_input(&path, cx);
                            editors::retarget(&old, input, cx);
                            super::explorer::refresh(cx);
                            editors::update_title(window, cx);
                        }
                    });
                })
                .detach();
        }
    }
}

/// Tells the file's language it was saved (a .cds file is applied to the running game when Live Patch is on).
fn tell_language(editor: &Entity<TextFileEditor>, path: &Path, cx: &mut App) {
    let Some(saved) = contributions::text_language(cx, path).and_then(|l| l.saved.clone()) else {
        return;
    };
    let text = editor.read(cx).state.read(cx).value().to_string();
    saved(text, path.to_path_buf(), cx);
}

fn create_text_editor(input: &EditorInput, window: &mut Window, cx: &mut App) -> EditorInstance {
    let path =
        (!input.resource.starts_with("Untitled-")).then(|| PathBuf::from(input.resource.as_ref()));
    let resource = input.resource.clone();
    let editor = cx.new(|cx| TextFileEditor::new(path, resource, window, cx));
    let mut instance = EditorInstance::new(editor.clone());
    let dirty = editor.downgrade();
    instance.is_dirty = Some(Rc::new(move |cx| {
        dirty.upgrade().is_some_and(|e| e.read(cx).is_dirty())
    }));
    let to_save = editor.clone();
    instance.save = Some(Rc::new(move |window, cx| {
        save(to_save.clone(), false, window, cx)
    }));
    let to_focus = editor.clone();
    instance.focus = Some(Rc::new(move |window, cx| {
        let state = to_focus.read(cx).state.clone();
        state.update(cx, |s, cx| s.focus(window, cx));
    }));
    instance
}

// ── Commands ─────────────────────────────────────────────────────────────────

/// A new untitled editor, holding `text` when given (the web build's `newUntitledFile` argument).
fn new_untitled(text: Option<SharedString>, window: &mut Window, cx: &mut App) {
    let name = {
        let w = cx.default_global::<Workspace>();
        w.untitled_counter += 1;
        let name: SharedString = format!("Untitled-{}", w.untitled_counter).into();
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            w.untitled_text.insert(name.clone(), text.to_string());
        }
        name
    };
    let input = EditorInput {
        type_id: TEXT_EDITOR,
        resource: name.clone(),
        title: name,
        icon: icons::FILE,
        description: None,
    };
    editors::open_editor(input, true, window, cx);
}

fn pick_paths(
    directories: bool,
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(PathBuf, &mut Window, &mut App) + 'static,
) {
    let answer = crate::platform::dialogs::prompt_for_paths(
        cx,
        PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: Some(
                if directories {
                    "Open Folder"
                } else {
                    "Open File"
                }
                .into(),
            ),
        },
    );
    window
        .spawn(cx, async move |cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = cx.update(|window, cx| then(path, window, cx));
        })
        .detach();
}

/// Quick Open (Ctrl+P): the folder's files, by name.
fn quick_open(window: &mut Window, cx: &mut App) {
    use crate::{
        platform::commands::RunCommand,
        workbench::quick_input::{self, QuickPickItem},
    };
    let mut items = Vec::new();
    if let Some(root) = folder(cx) {
        let excluded = super::explorer::excluded_names(cx);
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(read) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in read.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    if !super::explorer::is_excluded(&name, &excluded) {
                        stack.push(path);
                    }
                } else if items.len() < 20_000 {
                    let rel = path
                        .strip_prefix(&root)
                        .map(|r| r.display().to_string())
                        .unwrap_or_default();
                    items.push(QuickPickItem {
                        keys: None,
                        label: format!(
                            "{name}    {}",
                            rel.rsplit_once(['\\', '/']).map(|(d, _)| d).unwrap_or("")
                        )
                        .into(),
                        keywords: vec![rel.into()],
                        run: RunCommand::with_arg(
                            "workbench.action.files.openPath",
                            path.display().to_string(),
                        ),
                    });
                }
            }
        }
        items.sort_by(|a, b| a.label.cmp(&b.label));
    }
    // Open editors come first, as in VS Code's "recently opened".
    let open: Vec<QuickPickItem> = workbench::read(cx, |wb, _| {
        wb.all_editors()
            .filter(|e| {
                e.input.type_id == TEXT_EDITOR && !e.input.resource.starts_with("Untitled-")
            })
            .map(|e| QuickPickItem {
                keys: None,
                label: format!("{}    recently opened", e.input.title).into(),
                keywords: vec![e.input.resource.clone()],
                run: RunCommand::with_arg(
                    "workbench.action.files.openPath",
                    e.input.resource.clone(),
                ),
            })
            .collect()
    })
    .unwrap_or_default();
    let placeholder = if folder(cx).is_some() {
        "Search files by name"
    } else {
        "Open a folder to search its files"
    };
    quick_input::show(
        placeholder,
        open.into_iter().chain(items).collect(),
        window,
        cx,
    );
}

/// Runs one of the text editor's own actions in the active editor (Undo, Find, ...), for the Edit and Selection
/// menus: focus the editor, then dispatch the action to it.
pub fn run_editor_action(action: Box<dyn gpui_kit::Action>, window: &mut Window, cx: &mut App) {
    editor_action(action, window, cx)
}

fn editor_action(action: Box<dyn gpui_kit::Action>, window: &mut Window, cx: &mut App) {
    if let Some(editor) = active_text_editor(cx) {
        let state = editor.read(cx).state.clone();
        state.update(cx, |s, cx| s.focus(window, cx));
        window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
    }
}

pub fn activate(cx: &mut App) {
    contributions::register_editor_type(cx, TEXT_EDITOR, create_text_editor);

    let has_text = |cx: &App| active_text_editor(cx).is_some();
    let has_editor = |cx: &App| editors::has_active_editor(cx);

    let list: Vec<(Command, &[&str], Option<MenuEntry>)> = vec![
        (
            Command::with_arg(
                "workbench.action.files.newUntitledFile",
                "New Text File",
                new_untitled,
            )
            .category("File"),
            &["ctrl+n"],
            Some(MenuEntry::new(
                "file",
                "1_new",
                1.,
                "workbench.action.files.newUntitledFile",
            )),
        ),
        (
            Command::new(
                "workbench.action.files.openFile",
                "Open File...",
                |window, cx| {
                    pick_paths(false, window, cx, |path, window, cx| {
                        open_file(&path, true, window, cx)
                    })
                },
            )
            .category("File"),
            &["ctrl+o"],
            Some(MenuEntry::new(
                "file",
                "2_open",
                1.,
                "workbench.action.files.openFile",
            )),
        ),
        (
            Command::new(
                "workbench.action.files.openFolder",
                "Open Folder...",
                |window, cx| pick_paths(true, window, cx, |path, _, cx| open_folder(path, cx)),
            )
            .category("File"),
            &["ctrl+k ctrl+o"],
            Some(MenuEntry::new(
                "file",
                "2_open",
                2.,
                "workbench.action.files.openFolder",
            )),
        ),
        (
            Command::new("workbench.action.closeFolder", "Close Folder", close_folder)
                .category("Workspaces")
                .enabled(|cx| folder(cx).is_some()),
            &["ctrl+k f"],
            Some(MenuEntry::new(
                "file",
                "6_close",
                3.,
                "workbench.action.closeFolder",
            )),
        ),
        (
            Command::new("workbench.action.files.save", "Save", editors::save_active)
                .category("File")
                .enabled(has_editor),
            &["ctrl+s"],
            Some(MenuEntry::new(
                "file",
                "4_save",
                1.,
                "workbench.action.files.save",
            )),
        ),
        (
            Command::new(
                "workbench.action.files.saveAs",
                "Save As...",
                |window, cx| {
                    if let Some(e) = active_text_editor(cx) {
                        save(e, true, window, cx);
                    }
                },
            )
            .category("File")
            .enabled(has_text),
            &["ctrl+shift+s"],
            Some(MenuEntry::new(
                "file",
                "4_save",
                2.,
                "workbench.action.files.saveAs",
            )),
        ),
        (
            Command::new(
                "workbench.action.files.saveAll",
                "Save All",
                editors::save_all,
            )
            .category("File")
            .enabled(editors::any_dirty),
            &["ctrl+alt+s"],
            Some(MenuEntry::new(
                "file",
                "4_save",
                3.,
                "workbench.action.files.saveAll",
            )),
        ),
        (
            Command::new(
                "workbench.action.files.revert",
                "Revert File",
                |window, cx| {
                    if let Some(e) = active_text_editor(cx) {
                        e.update(cx, |e, cx| e.revert(window, cx));
                        editors::update_title(window, cx);
                    }
                },
            )
            .category("File")
            .enabled(has_text),
            &[],
            Some(MenuEntry::new(
                "file",
                "5_revert",
                1.,
                "workbench.action.files.revert",
            )),
        ),
        (
            Command::new("workbench.action.quickOpen", "Go to File...", quick_open),
            &["ctrl+p", "ctrl+e"],
            Some(MenuEntry::new(
                "go",
                "1_open",
                1.,
                "workbench.action.quickOpen",
            )),
        ),
        (
            Command::with_arg(
                "workbench.action.files.openPath",
                "Open Path",
                |arg, window, cx| {
                    if let Some(path) = arg {
                        open_file(Path::new(path.as_ref()), true, window, cx);
                    }
                },
            )
            .hidden(),
            &[],
            None,
        ),
        (
            Command::new(
                "editor.action.toggleWordWrap",
                "Toggle Word Wrap",
                |_, cx| {
                    // Toggles the setting, as VS Code's; each editor applies it when it draws.
                    let wrap = word_wrap(cx);
                    configuration::update(
                        cx,
                        "editor.wordWrap",
                        serde_json::json!(if wrap { "off" } else { "on" }),
                    );
                },
            )
            .category("View"),
            &["alt+z"],
            Some(
                MenuEntry::new(
                    "view",
                    "4_editor_toggles",
                    1.,
                    "editor.action.toggleWordWrap",
                )
                .title("Word Wrap")
                .checked(word_wrap),
            ),
        ),
    ];
    for (command, keys, menu) in list {
        let id = command.id.clone();
        commands::register(cx, command);
        // GPUI shows the last binding of an action, so the main key (listed first) is bound last.
        for key in keys.iter().rev() {
            keybindings::register(cx, key, &id);
        }
        if let Some(menu) = menu {
            menus::register(cx, menu);
        }
    }

    // The Edit and Selection menus run the text editor's own actions (its keys already work while it has focus).
    use gpui_kit::component::input as ed;
    type MakeAction = fn() -> Box<dyn gpui_kit::Action>;
    let edit: [(&str, &str, &'static str, &'static str, f32, MakeAction); 8] = [
        ("undo", "Undo", "edit", "1_do", 1., || Box::new(ed::Undo)),
        ("redo", "Redo", "edit", "1_do", 2., || Box::new(ed::Redo)),
        (
            "editor.action.clipboardCutAction",
            "Cut",
            "edit",
            "2_ccp",
            1.,
            || Box::new(ed::Cut),
        ),
        (
            "editor.action.clipboardCopyAction",
            "Copy",
            "edit",
            "2_ccp",
            2.,
            || Box::new(ed::Copy),
        ),
        (
            "editor.action.clipboardPasteAction",
            "Paste",
            "edit",
            "2_ccp",
            3.,
            || Box::new(ed::Paste),
        ),
        ("actions.find", "Find", "edit", "3_find", 1., || {
            Box::new(ed::Search)
        }),
        (
            "editor.action.startFindReplaceAction",
            "Replace",
            "edit",
            "3_find",
            2.,
            || Box::new(ed::Replace),
        ),
        (
            "editor.action.selectAll",
            "Select All",
            "selection",
            "1_basic",
            1.,
            || Box::new(ed::SelectAll),
        ),
    ];
    for (id, title, menu, group, order, make) in edit {
        commands::register(
            cx,
            Command::new(id, title, move |window, cx| {
                editor_action(make(), window, cx)
            })
            .enabled(has_text),
        );
        menus::register(cx, MenuEntry::new(menu, group, order, id));
    }

    contributions::register_status_item(
        cx,
        StatusItem {
            id: "status.editor.selection",
            alignment: Alignment::Right,
            priority: 100,
            text: Rc::new(|cx| {
                let editor = active_text_editor(cx)?;
                let pos = editor.read(cx).state.read(cx).cursor_position();
                Some(format!("Ln {}, Col {}", pos.line + 1, pos.character + 1).into())
            }),
            command: Some("workbench.action.gotoLine"),
            tooltip: Some("Go to Line/Column"),
        },
    );
    contributions::register_status_item(
        cx,
        StatusItem {
            id: "status.editor.mode",
            alignment: Alignment::Right,
            priority: 99,
            text: Rc::new(|cx| {
                let language = active_text_editor(cx)?.read(cx).language;
                Some(
                    crate::platform::contributions::text_language_name(cx, language)
                        .unwrap_or_else(|| language_label(language))
                        .into(),
                )
            }),
            command: Some("workbench.action.editor.changeLanguageMode"),
            tooltip: Some("Select Language Mode"),
        },
    );

    // Reopen the last folder, as VS Code does.
    if let Some(folder) = storage::get_string("workspace.folder")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
    {
        cx.default_global::<Workspace>().folder = Some(folder.clone());
        super::explorer::set_root(Some(folder), cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[test]
    fn picks_language_by_extension() {
        assert_eq!(language_for(Some(Path::new("main.rs"))), "rust");
        assert_eq!(language_for(Some(Path::new("App.TSX"))), "tsx");
        assert_eq!(language_for(Some(Path::new("code.cds"))), "plaintext");
        assert_eq!(language_for(None), "plaintext");
    }

    #[gpui_kit::test]
    fn typing_marks_the_file_dirty_and_saving_writes_it(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = std::env::temp_dir().join(format!("cds-native-files-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hello.txt");
        std::fs::write(&path, "hello").unwrap();

        let file = path.clone();
        let (editor, cx) = cx.add_window_view(|window, cx| {
            TextFileEditor::new(
                Some(file.clone()),
                file.display().to_string().into(),
                window,
                cx,
            )
        });
        cx.update(|window, cx| {
            let state = editor.read(cx).state.clone();
            state.update(cx, |s, cx| s.focus(window, cx));
        });
        cx.run_until_parked();
        assert!(
            !editor.read_with(cx, |e, _| e.is_dirty()),
            "a file just opened is clean"
        );
        assert_eq!(
            editor.read_with(cx, |e, cx| e.state.read(cx).value()),
            "hello"
        );

        cx.simulate_input(" world");
        cx.run_until_parked();
        assert!(
            editor.read_with(cx, |e, _| e.is_dirty()),
            "typing makes it dirty"
        );

        let saved = cx.update(|_, cx| editor.update(cx, |e, cx| e.write(&path, cx)));
        assert!(saved);
        assert!(
            !editor.read_with(cx, |e, _| e.is_dirty()),
            "saving makes it clean"
        );
        assert!(
            std::fs::read_to_string(&path).unwrap().contains("world"),
            "the typed text is on disk"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
