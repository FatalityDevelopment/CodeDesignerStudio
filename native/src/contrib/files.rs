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
        safe_file, storage,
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

/// Shows a file that opens in a feature's editor as text, or as bytes when it is none.
pub const REOPEN_AS_TEXT: &str = "workbench.action.reopenTextEditor";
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
    super::recent_folders::opened(&path);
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

/// A larger file is not read whole to show its bytes.
const MOST_AS_TEXT: u64 = 512 << 20;

/// The active editor's file, when it is open in a feature's own editor.
fn reopenable(cx: &App) -> Option<PathBuf> {
    let input = workbench::read(cx, |wb, _| wb.active_editor().map(|e| e.input.clone()))??;
    let path = PathBuf::from(input.resource.to_string());
    let own = contributions::file_editor(cx, &path)?;
    (input.type_id == own.type_id).then_some(path)
}

/// Opens a file as text with the cursor at a line and column (both from 0): a match Find in Files found.
pub fn open_at(
    path: &Path,
    line: u32,
    column: u32,
    pinned: bool,
    window: &mut Window,
    cx: &mut App,
) {
    editors::open_editor(file_input(path, cx), pinned, window, cx);
    if let Some(editor) = active_text_editor(cx) {
        let at = gpui_kit::component::input::Position {
            line,
            character: column,
        };
        editor.update(cx, |e, cx| {
            if e.loading {
                e.go_to = Some(at);
            } else {
                e.state
                    .update(cx, |s, cx| s.set_cursor_position(at, window, cx));
            }
        });
    }
}

/// Tree-sitter language for a file, by extension (`plaintext` when none fits).
pub fn language_for(path: Option<&Path>) -> &'static str {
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

/// How a file's bytes are its text.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Encoding {
    Utf8,
    /// Not UTF-8 (Latin-1, Shift-JIS, a binary file opened as text): each byte is the character of its number, so
    /// saving writes the same bytes again.
    Bytes,
}

fn decode(bytes: Vec<u8>) -> (String, Encoding) {
    match String::from_utf8(bytes) {
        Ok(text) => (text, Encoding::Utf8),
        Err(e) => (
            e.as_bytes().iter().map(|b| char::from(*b)).collect(),
            Encoding::Bytes,
        ),
    }
}

/// The bytes to save, or None when the text has a character the encoding has none for.
fn encode(text: &str, encoding: Encoding) -> Option<Vec<u8>> {
    match encoding {
        Encoding::Utf8 => Some(text.as_bytes().to_vec()),
        Encoding::Bytes => text.chars().map(|c| u8::try_from(c).ok()).collect(),
    }
}

/// A file as this editor last read or wrote it, to tell when another program changed it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct OnDisk {
    stamp: Option<(std::time::SystemTime, u64)>,
    hash: u64,
}

fn stamp(path: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

fn hash(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

/// A file's content as the editor shows it.
struct Content {
    text: String,
    encoding: Encoding,
    binary: Option<std::sync::Arc<Vec<u8>>>,
    disk: OnDisk,
}

fn read_content(path: &Path) -> std::io::Result<Content> {
    // Before reading: a change made meanwhile is then noticed.
    let stamp = stamp(path);
    let bytes = std::fs::read(path)?;
    let disk = OnDisk {
        stamp,
        hash: hash(&bytes),
    };
    // A NUL in the first 8000 bytes means binary, as VS Code decides: those files show in the hex view.
    if bytes.iter().take(8000).any(|b| *b == 0) {
        return Ok(Content {
            text: String::new(),
            encoding: Encoding::Bytes,
            binary: Some(std::sync::Arc::new(bytes)),
            disk,
        });
    }
    let (text, encoding) = decode(bytes);
    Ok(Content {
        text,
        encoding,
        binary: None,
        disk,
    })
}

/// How a save went.
#[derive(Clone, Debug, PartialEq)]
enum Written {
    Saved,
    /// Nothing to save: the file is shown as bytes, or could not be opened.
    Nothing,
    /// Another program changed the file since it was read here.
    Changed,
    /// The text has characters the file's encoding has none for.
    Unencodable,
    Failed(String),
}

/// How often an open file is looked at for changes made outside.
const WATCH: std::time::Duration = std::time::Duration::from_secs(1);
/// A larger binary file is not read again by itself (Revert File reads it).
const WATCHED_BINARY: usize = 64 << 20;

/// A larger file is read beside the UI, with "Loading…" shown meanwhile.
const READ_AT_ONCE: u64 = 1 << 20;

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
    /// The file is still being read: there is nothing to show or save yet.
    loading: bool,
    /// Where the cursor goes once it is read.
    go_to: Option<gpui_kit::component::input::Position>,
    encoding: Encoding,
    /// None for an untitled file, and one that could not be opened.
    disk: Option<OnDisk>,
    /// A registered language's checker (Code Designer Script), run a moment after typing stops.
    check: Option<crate::platform::contributions::TextCheck>,
    checking: Option<gpui_kit::Task<()>>,
    _watch: gpui_kit::Task<()>,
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
        let (mut text, mut encoding, mut binary) = (String::new(), Encoding::Utf8, None);
        let (mut disk, mut error) = (None, None);
        let loading = path
            .as_deref()
            .and_then(stamp)
            .is_some_and(|(_, size)| size > READ_AT_ONCE);
        match &path {
            Some(_) if loading => {}
            Some(p) => match read_content(p) {
                Ok(c) => {
                    (text, encoding, binary) = (c.text, c.encoding, c.binary);
                    disk = Some(c.disk);
                }
                Err(e) => error = Some(format!("Unable to open '{}': {e}", p.display())),
            },
            None => {
                text = cx
                    .default_global::<Workspace>()
                    .untitled_text
                    .remove(&resource)
                    .unwrap_or_default();
            }
        }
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
        if let Some(path) = path.clone().filter(|_| loading) {
            let read = cx.background_executor().spawn({
                let path = path.clone();
                async move { read_content(&path) }
            });
            cx.spawn_in(window, async move |this, cx| {
                let content = read.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.loading = false;
                    match content {
                        Ok(content) => this.show(content, window, cx),
                        Err(e) => {
                            this.error = Some(format!("Unable to open '{}': {e}", path.display()));
                            cx.notify();
                        }
                    }
                });
            })
            .detach();
        }
        let watch = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH).await;
                let Ok(watched) = this.update(cx, |this, _| this.watched()) else {
                    break;
                };
                let Some((path, disk)) = watched else {
                    continue;
                };
                // One that is gone or cannot be read now is tried again the next time.
                let changed = cx
                    .background_executor()
                    .spawn(async move {
                        let now = stamp(&path);
                        (now.is_some() && now != disk.stamp)
                            .then(|| read_content(&path).ok())
                            .flatten()
                    })
                    .await;
                if let Some(content) = changed
                    && this
                        .update_in(cx, |this, window, cx| {
                            this.follow_disk(disk, content, window, cx)
                        })
                        .is_err()
                {
                    break;
                }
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
            loading,
            go_to: None,
            encoding,
            disk,
            _watch: watch,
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

    /// Writes the text to `path`. The editor's own file is left alone when another program changed it since it was
    /// read here, unless `force`.
    fn write(&mut self, path: &Path, force: bool, cx: &mut Context<Self>) -> Written {
        let own = self.path.as_deref() == Some(path);
        if self.loading || self.error.is_some() || (self.binary.is_some() && own) {
            return Written::Nothing;
        }
        let bytes = match &self.binary {
            // Save As: a copy of the file.
            Some(bytes) => bytes.to_vec(),
            None => match encode(&self.state.read(cx).value(), self.encoding) {
                Some(bytes) => bytes,
                None => return Written::Unencodable,
            },
        };
        if own
            && !force
            && let Some(disk) = self.disk
        {
            match std::fs::read(path) {
                Ok(now) if hash(&now) != disk.hash && now != bytes => return Written::Changed,
                Ok(_) => {}
                // Deleted since: it is written again.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Written::Failed(e.to_string()),
            }
        }
        if let Err(e) = safe_file::write(path, &bytes) {
            return Written::Failed(e.to_string());
        }
        self.disk = Some(OnDisk {
            stamp: stamp(path),
            hash: hash(&bytes),
        });
        self.dirty = false;
        cx.notify();
        Written::Saved
    }

    /// Reads the file again, dropping what was typed.
    pub fn revert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        match read_content(&path) {
            Ok(content) => self.show(content, window, cx),
            Err(e) => output::log(
                cx,
                format!("[error] Unable to read '{}': {e}", path.display()),
            ),
        }
    }

    /// Shows what the file holds now, with the cursor where it was.
    fn show(&mut self, content: Content, window: &mut Window, cx: &mut Context<Self>) {
        self.encoding = content.encoding;
        self.binary = content.binary;
        self.disk = Some(content.disk);
        self.error = None;
        self.dirty = false;
        let go_to = self.go_to.take();
        self.state.update(cx, |s, cx| {
            let cursor = go_to.unwrap_or_else(|| s.cursor_position());
            s.set_value(content.text, window, cx);
            s.set_cursor_position(cursor, window, cx);
        });
        self.schedule_check(cx);
        cx.notify();
    }

    /// The file to look at for changes made outside, and what is known of it; None while there is nothing to follow.
    fn watched(&self) -> Option<(PathBuf, OnDisk)> {
        let large = self
            .binary
            .as_ref()
            .is_some_and(|b| b.len() > WATCHED_BINARY);
        if self.dirty || large {
            return None;
        }
        Some((self.path.clone()?, self.disk?))
    }

    /// Shows changes another program (or Claude) made to the file, as VS Code does. Text typed here since is kept:
    /// saving it then asks. `content` was read while the file was known here as `disk`.
    fn follow_disk(
        &mut self,
        disk: OnDisk,
        content: Content,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // Typed in, saved or read again meanwhile.
        if self.dirty || self.disk != Some(disk) {
            return;
        }
        if content.disk.hash == disk.hash {
            self.disk = Some(content.disk);
        } else {
            self.show(content, window, cx);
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
        if self.loading {
            return div()
                .size_full()
                .p(px(20.))
                .text_color(crate::theme::description_foreground())
                .child("Loading…")
                .into_any_element();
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
                                let (text, encoding) = decode(bytes.to_vec());
                                this.encoding = encoding;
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

/// Saves `editor`; an untitled one asks where (Save As).
fn save(editor: Entity<TextFileEditor>, save_as: bool, window: &mut Window, cx: &mut App) {
    let path = editor.read(cx).path.clone();
    match path {
        Some(path) if !save_as => save_to(editor, path, false, window, cx),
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
                    // The dialog asked about replacing a file that is there.
                    let _ = cx.update(|window, cx| save_to(editor, path, true, window, cx));
                })
                .detach();
        }
    }
}

/// Writes `editor` to `path` (its own file, or the one Save As picked); asks when it cannot be written as it is.
fn save_to(
    editor: Entity<TextFileEditor>,
    path: PathBuf,
    force: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let (message, detail, buttons): (String, String, &[&str]) =
        match editor.update(cx, |e, cx| e.write(&path, force, cx)) {
            Written::Saved => return saved(&editor, &path, window, cx),
            Written::Nothing => return,
            Written::Changed => (
                format!("{name} was changed by another program since you opened it."),
                "Overwrite replaces those changes with your text. Reload from Disk drops what you typed."
                    .into(),
                &["Overwrite", "Reload from Disk", "Cancel"],
            ),
            Written::Unencodable => (
                format!("{name} is not UTF-8, and your text has characters its encoding cannot hold."),
                "Saved as UTF-8, its other accented or Japanese characters are written differently than before, which \
                 programs reading the file may not expect."
                    .into(),
                &["Save as UTF-8", "Cancel"],
            ),
            Written::Failed(e) => {
                output::log(
                    cx,
                    format!("[error] Failed to save '{}': {e}", path.display()),
                );
                (format!("{name} was not saved."), e, &["OK"])
            }
        };
    let answer = crate::platform::dialogs::prompt(
        window,
        cx,
        gpui_kit::PromptLevel::Warning,
        &message,
        Some(&detail),
        buttons,
    );
    let button = |ix: usize| buttons.get(ix).copied().unwrap_or_default();
    let answer = async move { answer.await.map(button).unwrap_or_default() };
    window
        .spawn(cx, async move |cx| {
            let chosen = answer.await;
            let _ = cx.update(|window, cx| match chosen {
                "Overwrite" => save_to(editor, path, true, window, cx),
                "Reload from Disk" => {
                    editor.update(cx, |e, cx| e.revert(window, cx));
                    editors::update_title(window, cx);
                }
                "Save as UTF-8" => {
                    editor.update(cx, |e, _| e.encoding = Encoding::Utf8);
                    save_to(editor, path, force, window, cx);
                }
                _ => {}
            });
        })
        .detach();
}

/// What follows a save: the tab takes a new file's name, and the settings and the file's language hear of it.
fn saved(editor: &Entity<TextFileEditor>, path: &Path, window: &mut Window, cx: &mut App) {
    output::log(cx, format!("Saved {}", path.display()));
    if editor.read(cx).path.as_deref() != Some(path) {
        let old = editor.update(cx, |e, _| {
            e.path = Some(path.to_owned());
            std::mem::replace(&mut e.resource, path.display().to_string().into())
        });
        let input = file_input(path, cx);
        editors::retarget(&old, input, cx);
        super::explorer::refresh(cx);
    }
    super::settings::file_saved(path, cx);
    tell_language(editor, path, cx);
    editors::update_title(window, cx);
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

/// Files Quick Open lists at most.
const MOST_FILES: usize = 20_000;

/// The files under `root` with their paths from it, those nearest to it first.
fn files_under(root: &Path, excluded: &[String]) -> Vec<(PathBuf, String)> {
    let mut files = Vec::new();
    let mut folders = std::collections::VecDeque::from([root.to_owned()]);
    while let Some(dir) = folders.pop_front() {
        let Ok(read) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !super::explorer::is_excluded(&name, excluded) {
                    folders.push_back(path);
                }
                continue;
            }
            if files.len() >= MOST_FILES {
                return files;
            }
            let rel = path
                .strip_prefix(root)
                .map(|r| r.display().to_string())
                .unwrap_or_default();
            files.push((path, rel));
        }
    }
    files
}

/// Quick Open (Ctrl+P): the folder's files, by name.
fn quick_open(window: &mut Window, cx: &mut App) {
    use crate::{
        platform::commands::RunCommand,
        workbench::quick_input::{self, QuickPickItem},
    };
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
    let Some(root) = folder(cx) else {
        quick_input::show("Open a folder to search its files", open, window, cx);
        return;
    };
    // The folder may be large or on a slow disk: its files follow when they are found.
    let pick = quick_input::show_while_loading("Search files by name", open, window, cx);
    let excluded = super::explorer::excluded_names(cx);
    let files = cx.background_executor().spawn(async move {
        let mut items: Vec<QuickPickItem> = files_under(&root, &excluded)
            .into_iter()
            .map(|(path, rel)| {
                let (dir, name) = rel.rsplit_once(['\\', '/']).unwrap_or(("", &rel));
                QuickPickItem {
                    keys: None,
                    label: format!("{name}    {dir}").into(),
                    run: RunCommand::with_arg(
                        "workbench.action.files.openPath",
                        path.display().to_string(),
                    ),
                    keywords: vec![rel.into()],
                }
            })
            .collect();
        items.sort_by(|a, b| a.label.cmp(&b.label));
        items
    });
    window
        .spawn(cx, async move |cx| {
            let items = files.await;
            let _ = cx.update(|window, cx| pick.finish(items, window, cx));
        })
        .detach();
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
                REOPEN_AS_TEXT,
                "Reopen Editor With Text Editor",
                |window, cx| {
                    let Some(path) = reopenable(cx) else { return };
                    // A disk image of many gigabytes would fill the memory.
                    match std::fs::metadata(&path) {
                        Ok(m) if m.is_file() && m.len() <= MOST_AS_TEXT => {
                            open_as_text(&path, window, cx)
                        }
                        Ok(m) if m.is_file() => crate::platform::notifications::info(
                            cx,
                            "This file is too large to show as text or bytes.",
                        ),
                        _ => {}
                    }
                },
            )
            .category("File")
            .enabled(|cx| reopenable(cx).is_some()),
            &[],
            None,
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

        let saved = cx.update(|_, cx| editor.update(cx, |e, cx| e.write(&path, false, cx)));
        assert_eq!(saved, Written::Saved);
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

    /// A file with `bytes`, open in an editor.
    fn opened<'a>(
        name: &str,
        bytes: &[u8],
        cx: &'a mut TestAppContext,
    ) -> (
        PathBuf,
        Entity<TextFileEditor>,
        &'a mut gpui_kit::VisualTestContext,
    ) {
        cx.update(gpui_kit::init);
        let path =
            std::env::temp_dir().join(format!("cds-native-files-{}-{name}", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let file = path.clone();
        let (editor, cx) = cx.add_window_view(|window, cx| {
            let resource = file.display().to_string().into();
            TextFileEditor::new(Some(file.clone()), resource, window, cx)
        });
        cx.update(|window, cx| {
            let state = editor.read(cx).state.clone();
            state.update(cx, |s, cx| s.focus(window, cx));
        });
        cx.run_until_parked();
        (path, editor, cx)
    }

    #[gpui_kit::test]
    fn saving_a_binary_file_leaves_it_alone(cx: &mut TestAppContext) {
        let bytes = b"\x7fELF\0\x01\x02\xff";
        let (path, editor, cx) = opened("game.elf", bytes, cx);
        cx.update(|window, cx| save(editor.clone(), false, window, cx));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        // Save As copies it.
        let copy = path.with_extension("copy");
        let written = editor.update(cx, |e, cx| e.write(&copy, true, cx));
        assert_eq!(written, Written::Saved);
        assert_eq!(std::fs::read(&copy).unwrap(), bytes);
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(copy);
    }

    #[gpui_kit::test]
    fn text_that_is_not_utf8_keeps_its_bytes(cx: &mut TestAppContext) {
        let (path, editor, cx) = opened("latin.txt", b" caf\xe9 \x83\x5c\r\n", cx);
        cx.simulate_input("x");
        let write = |cx: &mut gpui_kit::VisualTestContext| {
            editor.update(cx, |e, cx| e.write(&path, false, cx))
        };
        assert_eq!(write(cx), Written::Saved);
        assert_eq!(std::fs::read(&path).unwrap(), b"x caf\xe9 \x83\x5c\r\n");
        cx.simulate_input("\u{3042}");
        assert_eq!(write(cx), Written::Unencodable);
        assert_eq!(std::fs::read(&path).unwrap(), b"x caf\xe9 \x83\x5c\r\n");
        let _ = std::fs::remove_file(path);
    }

    #[gpui_kit::test]
    fn another_programs_changes_are_shown_or_asked_about(cx: &mut TestAppContext) {
        let (path, editor, cx) = opened("shared.txt", b"old", cx);
        let text = |cx: &mut gpui_kit::VisualTestContext| {
            editor.read_with(cx, |e, cx| e.state.read(cx).value().to_string())
        };
        // Nothing typed here: the new text is shown.
        std::fs::write(&path, "claude's edit").unwrap();
        cx.executor().advance_clock(WATCH * 2);
        cx.run_until_parked();
        assert_eq!(text(cx), "claude's edit");
        assert!(!editor.read_with(cx, |e, _| e.is_dirty()));

        // Typed here too: what was typed stays, and saving asks first.
        cx.simulate_input("mine ");
        std::fs::write(&path, "claude's second edit").unwrap();
        cx.executor().advance_clock(WATCH * 2);
        cx.run_until_parked();
        assert_eq!(text(cx), "mine claude's edit");
        cx.update(|window, cx| save(editor.clone(), false, window, cx));
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "claude's second edit"
        );
        cx.simulate_prompt_answer("Overwrite");
        cx.run_until_parked();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "mine claude's edit"
        );
        assert!(!editor.read_with(cx, |e, _| e.is_dirty()));
        let _ = std::fs::remove_file(path);
    }

    #[gpui_kit::test]
    fn a_file_that_could_not_be_opened_is_not_written(cx: &mut TestAppContext) {
        let (path, _, cx) = opened("missing.txt", b"", cx);
        std::fs::remove_file(&path).unwrap();
        let file = path.clone();
        let editor = cx.update(|window, cx| {
            cx.new(|cx| TextFileEditor::new(Some(file), "missing".into(), window, cx))
        });
        let written = editor.update(cx, |e, cx| e.write(&path, true, cx));
        assert_eq!(written, Written::Nothing);
        assert!(!path.exists());
    }

    #[gpui_kit::test]
    fn a_large_file_is_read_beside_the_ui(cx: &mut TestAppContext) {
        let path = std::env::temp_dir().join(format!("cds-large-{}.txt", std::process::id()));
        let text = "line\n".repeat(READ_AT_ONCE as usize / 5 + 1);
        std::fs::write(&path, &text).unwrap();
        cx.update(gpui_kit::init);
        let file = path.clone();
        let (editor, cx) = cx.add_window_view(|window, cx| {
            TextFileEditor::new(Some(file), "large.txt".into(), window, cx)
        });
        // Saving now must not empty the file.
        let early = editor.update(cx, |e, cx| e.loading.then(|| e.write(&path, true, cx)));
        assert!(early.is_none_or(|w| w == Written::Nothing));
        cx.run_until_parked();
        editor.read_with(cx, |e, cx| {
            assert!(!e.loading && !e.is_dirty());
            assert_eq!(e.state.read(cx).value().len(), text.len());
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn lists_the_files_near_the_folder_first() {
        let root = std::env::temp_dir().join(format!("cds-quick-open-{}", std::process::id()));
        std::fs::create_dir_all(root.join("a/b")).unwrap();
        std::fs::create_dir_all(root.join("node_modules")).unwrap();
        for f in ["a/b/deep.txt", "a/mid.txt", "top.txt", "node_modules/no.js"] {
            std::fs::write(root.join(f), "").unwrap();
        }
        let found: Vec<String> = files_under(&root, &["node_modules".into()])
            .into_iter()
            .map(|(_, rel)| rel.replace('\\', "/"))
            .collect();
        assert_eq!(found, ["top.txt", "a/mid.txt", "a/b/deep.txt"]);
        std::fs::remove_dir_all(root).unwrap();
    }
}
