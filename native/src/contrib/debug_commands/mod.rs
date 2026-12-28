//! The Debug page (`web/src/contrib/debugCommands/debugCommands.tsx`), as Code Designer's: the script commands in
//! `<Mods folder>/debug-commands.json` (bots, lobby tools, memory pokes, mod installers...) as cards, each run in a
//! new terminal in the Mods folder (or its own working folder) with one click. As the Settings editor: a search over
//! every command and a table of contents of the categories (groups, " · " between levels), with each command line
//! coloured. Commands are added, edited, deleted, imported and exported here (or from the command palette) or in the
//! file by hand; the page follows the file.
//!
//! Scripts reach the game and the online servers through the servers' debug API (`ps2Online.debugApiPort`) and the
//! Code Designer Bridge, as they did from Code Designer.

pub mod model;

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, ClipboardItem, Context, Entity, FocusHandle,
    Focusable, InteractiveElement, IntoElement, ParentElement, PathPromptOptions, PromptLevel,
    Render, Rgba, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};
use serde_json::json;

use crate::{
    base::icons::{self, Glyph, icon},
    platform::{
        commands::{self, Command, RunCommand},
        configuration::{self, Kind, Section, Setting},
        contributions::{self, EditorInput, EditorInstance},
        dialogs, output,
    },
    theme,
    workbench::{
        self, parts,
        quick_input::{self, QuickPickItem},
    },
};
use model::{
    COMMANDS_FILE, Category, DebugCommand, DebugCommandsFile, GROUP_SEPARATOR, TokenKind,
    category_tree, command_line, group_commands, highlight_command, in_category, matches,
    merge_commands, parse_commands, serialize_commands, unique_id,
};

pub const DEBUG_COMMANDS: &str = "debugCommands.page";
const MODS_SETTING: &str = "debugCommands.modsFolder";

fn input() -> EditorInput {
    EditorInput {
        type_id: DEBUG_COMMANDS,
        resource: "debug-commands".into(),
        title: "Debug".into(),
        icon: icons::DEBUG_CONSOLE,
        description: None,
    }
}

/// The Debug page last opened, for the commands that act on it.
#[derive(Default)]
struct Page(Option<gpui_kit::WeakEntity<DebugCommandsPage>>);
impl gpui_kit::Global for Page {}

/// Opens the Debug page, then runs `f` on it.
fn on_page(
    window: &mut Window,
    cx: &mut App,
    f: impl FnOnce(&mut DebugCommandsPage, &mut Window, &mut Context<DebugCommandsPage>) + 'static,
) {
    show(window, cx);
    window.defer(cx, move |window, cx| {
        let page = cx.try_global::<Page>().and_then(|p| p.0.clone());
        if let Some(page) = page {
            let _ = page.update(cx, |page, cx| f(page, window, cx));
        }
    });
}

pub fn show(window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(input(), true, window, cx);
}

/// The Mods folder the commands live in (None until one is chosen).
fn mods_folder(cx: &App) -> Option<PathBuf> {
    let f = configuration::get_string(cx, MODS_SETTING)
        .trim()
        .to_owned();
    (!f.is_empty()).then(|| PathBuf::from(f))
}

/// The list in `folder`, or why it could not be read (a missing file is an empty list).
fn read_file(folder: &Path) -> (DebugCommandsFile, String) {
    match std::fs::read_to_string(folder.join(COMMANDS_FILE)) {
        Ok(text) => match parse_commands(&text) {
            Ok(file) => (file, String::new()),
            Err(e) => (
                DebugCommandsFile::default(),
                format!("{COMMANDS_FILE} could not be read: {e}"),
            ),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            (DebugCommandsFile::default(), String::new())
        }
        Err(e) => (
            DebugCommandsFile::default(),
            format!("{COMMANDS_FILE} could not be read: {e}"),
        ),
    }
}

fn modified(folder: &Path) -> Option<SystemTime> {
    std::fs::metadata(folder.join(COMMANDS_FILE))
        .and_then(|m| m.modified())
        .ok()
}

fn write_file(folder: &Path, file: &DebugCommandsFile) -> Result<(), String> {
    crate::base::safe_file::write_quick(
        &folder.join(COMMANDS_FILE),
        serialize_commands(file).as_bytes(),
    )
    .map_err(|e| e.to_string())
}

fn choose_folder(cx: &mut App) {
    let answer = dialogs::prompt_for_paths(
        cx,
        PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose the Mods folder (it holds debug-commands.json)".into()),
        },
    );
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = answer.await
            && let Some(path) = paths.into_iter().next()
        {
            cx.update(|cx| {
                configuration::update(cx, MODS_SETTING, json!(path.display().to_string()))
            });
        }
    })
    .detach();
}

/// The folder a command runs in: its `cwd` under the Mods folder.
fn run_folder(folder: &Path, c: &DebugCommand) -> PathBuf {
    let cwd = c.cwd.trim();
    if cwd.is_empty() {
        folder.to_owned()
    } else {
        folder.join(cwd)
    }
}

fn run(c: &DebugCommand, window: &mut Window, cx: &mut App) {
    let Some(folder) = mods_folder(cx) else {
        return;
    };
    crate::contrib::terminal::run_in_new_terminal(
        Some(run_folder(&folder, c)),
        &command_line(c),
        window,
        cx,
    );
}

/// The command's help: its Markdown file in the editor.
fn open_help(c: &DebugCommand, window: &mut Window, cx: &mut App) {
    let Some(folder) = mods_folder(cx) else {
        return;
    };
    let file = c.readme.split('#').next().unwrap_or_default();
    crate::contrib::files::open_file(&folder.join(file), true, window, cx);
}

/// The colour of a piece of a command line (`.dc-tok-*`).
fn token_colour(kind: TokenKind) -> Rgba {
    match kind {
        TokenKind::Program => rgb(0xdcdcaa),
        TokenKind::Path => rgb(0x4ec9b0),
        TokenKind::Subcommand => rgb(0xc586c0),
        TokenKind::Flag => rgb(0x569cd6),
        TokenKind::Param | TokenKind::Variable => rgb(0x9cdcfe),
        TokenKind::String => rgb(0xce9178),
        TokenKind::Number => rgb(0xb5cea8),
        TokenKind::Operator => rgb(0x808080),
        TokenKind::Text | TokenKind::Space => rgb(0xd4d4d4),
    }
}

/// A command line, coloured as code (`.dc-code`).
fn code_line(line: &str) -> AnyElement {
    let body: AnyElement = if line.is_empty() {
        div()
            .italic()
            .opacity(0.6)
            .child("(nothing to run)")
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_wrap()
            .children(highlight_command(line).into_iter().map(|(kind, text)| {
                div()
                    .text_color(token_colour(kind))
                    .when(kind == TokenKind::Program, |d| {
                        d.font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    })
                    .when(kind == TokenKind::Variable, |d| d.italic())
                    .child(text.replace(' ', "\u{a0}"))
            }))
            .into_any_element()
    };
    // `.dc-code`: a faint border, and the focus colour down the left edge only.
    div()
        .flex()
        .rounded(px(4.))
        .overflow_hidden()
        .bg(rgb(0x1e1e1e))
        .child(div().w(px(3.)).flex_none().bg(theme::focus_border()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .font_family(theme::MONO_FONT)
                .text_size(px(12.))
                .line_height(px(18.))
                .px(px(10.))
                .py(px(6.))
                .border_1()
                .border_l_0()
                .rounded_r(px(4.))
                .border_color(rgba(0xffffff14))
                .text_color(rgb(0xd4d4d4))
                .child(body),
        )
        .into_any_element()
}

/// The fields of the command editor: key, label, placeholder, wide.
const EDITOR_FIELDS: [(&str, &str, &str, bool); 8] = [
    ("name", "Name", "Add bots", false),
    ("group", "Group", "SOCOM II · Bots", false),
    ("description", "Description", "", true),
    (
        "interpreter",
        "Interpreter",
        "python (empty for a plain command)",
        false,
    ),
    ("script", "Script", "SOCOM2/bots/socom_bots.py", false),
    ("args", "Arguments", "add 1 5", true),
    (
        "cwd",
        "Working folder",
        "relative to the Mods folder (\"\" = Mods, \"..\" = its parent)",
        false,
    ),
    ("readme", "Help", "SOCOM2/README.md#heading", false),
];

/// The command being edited: what it was (a new one has no id) and a field per value.
struct Editing {
    start: DebugCommand,
    fields: Vec<(&'static str, Entity<InputState>)>,
}

impl Editing {
    fn value(&self, cx: &App) -> DebugCommand {
        let mut c = self.start.clone();
        for (key, state) in &self.fields {
            c.set_field(key, state.read(cx).value().to_string());
        }
        c
    }
}

pub struct DebugCommandsPage {
    focus: FocusHandle,
    search: Entity<InputState>,
    /// The category shown ("" for all).
    category: String,
    editing: Option<Editing>,
    /// The list as last read: its folder, the file, why it could not be read, and the file's time then.
    folder: Option<PathBuf>,
    file: DebugCommandsFile,
    problem: String,
    read_at: Option<SystemTime>,
    _subscriptions: Vec<Subscription>,
}

impl DebugCommandsPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search commands: name, group, description, command line")
        });
        let changed = cx.subscribe(&search, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            focus: cx.focus_handle(),
            search,
            category: String::new(),
            editing: None,
            folder: None,
            file: DebugCommandsFile::default(),
            problem: String::new(),
            read_at: None,
            _subscriptions: vec![changed],
        }
    }

    /// Reads the list again when the folder changed or the file did (by hand, by git, by Code Designer).
    fn refresh(&mut self, cx: &App) {
        let folder = mods_folder(cx);
        let at = folder.as_deref().and_then(modified);
        if folder == self.folder && at == self.read_at {
            return;
        }
        let (file, problem) = folder
            .as_deref()
            .map(read_file)
            .unwrap_or_else(|| (DebugCommandsFile::default(), String::new()));
        self.file = file;
        self.problem = problem;
        self.folder = folder;
        self.read_at = at;
        // A category that is gone (its last command deleted, the file changed) falls back to all.
        if !self.category.is_empty()
            && !self
                .file
                .commands
                .iter()
                .any(|c| in_category(c, &self.category))
        {
            self.category.clear();
        }
    }

    fn save(&mut self, file: DebugCommandsFile, cx: &mut Context<Self>) -> Result<(), String> {
        let folder = mods_folder(cx).ok_or("Choose the Mods folder first.")?;
        // A file that does not read would lose every command in it.
        if let (_, problem) = read_file(&folder)
            && !problem.is_empty()
        {
            self.problem = problem.clone();
            cx.notify();
            return Err(format!("{problem}. It was left as it is: repair it first."));
        }
        write_file(&folder, &file)?;
        self.read_at = modified(&folder);
        self.folder = Some(folder);
        self.file = file;
        self.problem.clear();
        cx.notify();
        Ok(())
    }

    fn edit(&mut self, start: DebugCommand, window: &mut Window, cx: &mut Context<Self>) {
        let fields = EDITOR_FIELDS
            .iter()
            .map(|(key, _, placeholder, _)| {
                let value = start.field(key).to_owned();
                let state = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(*placeholder)
                        .default_value(value)
                });
                cx.subscribe(&state, |_, _, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change) {
                        cx.notify();
                    }
                })
                .detach();
                (*key, state)
            })
            .collect();
        self.editing = Some(Editing { start, fields });
        cx.notify();
    }

    fn new_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if mods_folder(cx).is_none() {
            choose_folder(cx);
            return;
        }
        let groups: Vec<String> = group_commands(&self.file.commands)
            .into_iter()
            .map(|(g, _)| g)
            .collect();
        let group = if groups.contains(&self.category) {
            self.category.clone()
        } else {
            groups.first().cloned().unwrap_or_else(|| "General".into())
        };
        self.edit(
            DebugCommand {
                group,
                interpreter: "python".into(),
                ..Default::default()
            },
            window,
            cx,
        );
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(editing) = &self.editing else {
            return;
        };
        let mut c = editing.value(cx);
        let start = editing.start.clone();
        if c.name.trim().is_empty() {
            output::log(cx, "[warning] Give the command a name.");
            return;
        }
        c.name = c.name.trim().to_owned();
        c.group = Some(c.group.trim().to_owned())
            .filter(|g| !g.is_empty())
            .unwrap_or_else(|| "General".into());
        let mut file = self.file.clone();
        if start.id.is_empty() {
            let mut taken = file.commands.iter().map(|x| x.id.clone()).collect();
            c.id = unique_id(&c.name, &mut taken);
            file.commands.push(c);
        } else {
            c.id = start.id.clone();
            for x in &mut file.commands {
                if x.id == start.id {
                    *x = c.clone();
                }
            }
        }
        match self.save(file, cx) {
            Ok(()) => self.editing = None,
            Err(e) => output::log(cx, format!("[error] Could not save {COMMANDS_FILE}: {e}")),
        }
        cx.notify();
    }

    fn delete(&mut self, c: DebugCommand, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Delete the command {}?", c.name),
            Some(&format!(
                "It is removed from {COMMANDS_FILE}. The script itself is not touched."
            )),
            &["Delete", "Cancel"],
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    let mut file = this.file.clone();
                    file.commands.retain(|x| x.id != c.id);
                    if let Err(e) = this.save(file, cx) {
                        output::log(cx, format!("[error] Could not save {COMMANDS_FILE}: {e}"));
                    }
                });
            }
        })
        .detach();
    }

    fn import(&mut self, cx: &mut Context<Self>) {
        if mods_folder(cx).is_none() {
            choose_folder(cx);
            return;
        }
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Import commands from a debug-commands.json".into()),
            },
        );
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let incoming = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|t| parse_commands(&t));
                match incoming {
                    Ok(incoming) => {
                        let (commands, added, skipped) =
                            merge_commands(&this.file.commands, &incoming.commands);
                        if added > 0 {
                            let file = DebugCommandsFile {
                                commands,
                                ..this.file.clone()
                            };
                            if let Err(e) = this.save(file, cx) {
                                output::log(cx, format!("[error] Could not save: {e}"));
                                return;
                            }
                        }
                        output::log(
                            cx,
                            format!(
                                "Imported {added} command{}{}.",
                                if added == 1 { "" } else { "s" },
                                if skipped > 0 {
                                    format!(" ({skipped} already here)")
                                } else {
                                    String::new()
                                }
                            ),
                        );
                    }
                    Err(e) => output::log(
                        cx,
                        format!("[error] Could not import {}: {e}", path.display()),
                    ),
                }
            });
        })
        .detach();
    }

    /// Writes the shown category's commands (every command under All Commands) to a file of its own.
    fn export(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = mods_folder(cx) else {
            choose_folder(cx);
            return;
        };
        let commands: Vec<DebugCommand> = self
            .file
            .commands
            .iter()
            .filter(|c| in_category(c, &self.category))
            .cloned()
            .collect();
        if commands.is_empty() {
            output::log(cx, "There are no commands to export.");
            return;
        }
        let name = if self.category.is_empty() {
            COMMANDS_FILE.to_owned()
        } else {
            let slug: String = self
                .category
                .split(GROUP_SEPARATOR)
                .collect::<Vec<_>>()
                .join("-")
                .to_lowercase()
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' {
                        c
                    } else {
                        '-'
                    }
                })
                .collect();
            format!("{slug}-commands.json")
        };
        let version = self.file.version;
        let answer = dialogs::prompt_for_new_path(cx, &folder, Some(&name));
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(path))) = answer.await {
                let n = commands.len();
                let text = serialize_commands(&DebugCommandsFile { version, commands });
                let line = match std::fs::write(&path, text) {
                    Ok(()) => format!(
                        "Exported {n} command{} to {}.",
                        if n == 1 { "" } else { "s" },
                        path.display()
                    ),
                    Err(e) => format!("[error] Could not export: {e}"),
                };
                cx.update(|cx| output::log(cx, line));
            }
        })
        .detach();
    }
}

impl Focusable for DebugCommandsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn toolbar_action(
    id: &'static str,
    glyph: Glyph,
    tip: impl Into<SharedString>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let tip: SharedString = tip.into();
    parts::action_button(id, glyph).tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
}

fn secondary_button(
    id: impl Into<SharedString>,
    label: &'static str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(4.))
        .py(px(4.))
        .px(px(11.))
        .rounded(px(2.))
        .bg(rgb(0x3a3d41))
        .text_color(theme::foreground())
        .hover(|s| s.bg(rgb(0x45494e)))
        .cursor_pointer()
        .child(label)
}

impl DebugCommandsPage {
    fn render_setup(&self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(10.))
            .px(px(24.))
            .py(px(16.))
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child("Debug"),
            )
            .child(format!(
                "Script commands (bots, lobby tools, memory pokes) from a Mods folder's {COMMANDS_FILE}, as Code Designer's Debug page showed them."
            ))
            .child("Choose the folder here, or in Settings under Debug Commands › Mods Folder.")
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        parts::primary_button("dc-choose", "Choose the Mods folder...")
                            .cursor_pointer()
                            .on_click(cx.listener(|_, _: &ClickEvent, _, cx| choose_folder(cx))),
                    )
                    .child(secondary_button("dc-settings", "Open Settings").on_click(
                        |_, window, cx| commands::execute("workbench.action.openSettings", window, cx),
                    )),
            )
            .into_any_element()
    }

    fn render_toc(
        &self,
        tree: &[Category],
        depth: usize,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for cat in tree {
            let path = cat.path.clone();
            let active = !searching && self.category == cat.path;
            out.push(
                parts::list_row(
                    SharedString::from(format!("dc-toc-{}", cat.path)),
                    active,
                    false,
                )
                .pl(px(8. + 14. * depth as f32))
                .pr(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(cat.name.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .opacity(0.7)
                        .child(cat.count.to_string()),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.search.update(cx, |s, cx| s.set_value("", window, cx));
                    this.category = path.clone();
                    cx.notify();
                }))
                .into_any_element(),
            );
            out.extend(self.render_toc(&cat.children, depth + 1, searching, cx));
        }
        out
    }

    fn render_card(&self, c: &DebugCommand, cx: &mut Context<Self>) -> AnyElement {
        let line = command_line(c);
        let id = c.id.clone();
        let (help, edit, delete, play) = (c.clone(), c.clone(), c.clone(), c.clone());
        let copy_line = line.clone();
        let run_tip = if c.cwd.is_empty() {
            "Run in a new terminal".to_owned()
        } else {
            format!("Run in a new terminal in {}", c.cwd)
        };
        div()
            .id(SharedString::from(format!("dc-card-{id}")))
            .group("dc-card")
            .flex_basis(px(380.))
            .flex_grow(1.)
            .min_w(px(300.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(4.))
            .border_1()
            .border_color(theme::widget_border())
            .bg(theme::editor_widget_bg())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(c.name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(2.))
                            .opacity(0.6)
                            .group_hover("dc-card", |s| s.opacity(1.))
                            .when(!c.readme.is_empty(), |d| {
                                d.child(
                                    toolbar_action(
                                        "dc-help",
                                        icons::QUESTION,
                                        format!("Help: {}", c.readme),
                                    )
                                    .id(SharedString::from(format!("dc-help-{id}")))
                                    .on_click(move |_, window, cx| open_help(&help, window, cx)),
                                )
                            })
                            .child(
                                toolbar_action("dc-copy", icons::COPY, "Copy the command line")
                                    .id(SharedString::from(format!("dc-copy-{id}")))
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy_line.clone(),
                                        ))
                                    }),
                            )
                            .child(
                                toolbar_action("dc-edit", icons::EDIT, "Edit")
                                    .id(SharedString::from(format!("dc-edit-{id}")))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.edit(edit.clone(), window, cx)
                                        },
                                    )),
                            )
                            .child(
                                toolbar_action("dc-delete", icons::TRASH, "Delete")
                                    .id(SharedString::from(format!("dc-delete-{id}")))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            this.delete(delete.clone(), window, cx)
                                        },
                                    )),
                            ),
                    ),
            )
            .when(!c.description.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .opacity(0.85)
                        .line_height(px(17.))
                        .child(c.description.clone()),
                )
            })
            .child(code_line(&line))
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(!c.cwd.is_empty(), |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(11.))
                                .text_color(theme::description_foreground())
                                .child(
                                    icon(icons::FOLDER, px(13.))
                                        .text_color(theme::description_foreground()),
                                )
                                .child(c.cwd.clone()),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        parts::primary_button(SharedString::from(format!("dc-run-{id}")), "Run")
                            .items_center()
                            .gap(px(4.))
                            .cursor_pointer()
                            .tooltip(move |w, cx| Tooltip::new(run_tip.clone()).build(w, cx))
                            .on_click(move |_, window, cx| run(&play, window, cx)),
                    ),
            )
            .into_any_element()
    }

    fn render_editor(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let editing = self.editing.as_ref()?;
        let value = editing.value(cx);
        let title = if editing.start.id.is_empty() {
            "New command".to_owned()
        } else {
            format!("Edit {}", editing.start.name)
        };
        let fields = editing.fields.iter().map(|(key, state)| {
            let (_, label, _, wide) = EDITOR_FIELDS
                .iter()
                .find(|(k, ..)| k == key)
                .copied()
                .unwrap_or((key, key, "", false));
            let label = if *key == "args" && value.script.trim().is_empty() {
                "Command"
            } else {
                label
            };
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .text_size(px(12.))
                .when(wide, |d| d.w_full())
                .when(!wide, |d| d.flex_basis(px(300.)).flex_grow(1.))
                .child(label)
                .child(Input::new(state).small())
        });
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .mb(px(8.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(4.))
                .border_1()
                .border_color(theme::focus_border())
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(12.))
                        .gap_y(px(6.))
                        .children(fields),
                )
                .child(code_line(&command_line(&value)))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            parts::primary_button("dc-save", "Save")
                                .cursor_pointer()
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.submit(cx)),
                                ),
                        )
                        .child(
                            secondary_button("dc-cancel", "Cancel").on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.editing = None;
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .into_any_element(),
        )
    }
}

impl Render for DebugCommandsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh(cx);
        let Some(mods) = mods_folder(cx) else {
            return self.render_setup(cx);
        };
        let search = self.search.read(cx).value().trim().to_owned();
        let searching = !search.is_empty();
        let shown: Vec<DebugCommand> = self
            .file
            .commands
            .iter()
            .filter(|c| {
                if searching {
                    matches(c, &search)
                } else {
                    in_category(c, &self.category)
                }
            })
            .cloned()
            .collect();
        let groups = group_commands(&shown);
        let tree = category_tree(&self.file.commands);
        let title = if searching {
            format!(
                "{} Command{} Found",
                shown.len(),
                if shown.len() == 1 { "" } else { "s" }
            )
        } else if self.category.is_empty() {
            "All Commands".into()
        } else {
            self.category
                .split(GROUP_SEPARATOR)
                .collect::<Vec<_>>()
                .join(" › ")
        };
        let category = self.category.clone();
        let section_title = |group: &str| {
            if !searching && category == group {
                String::new()
            } else {
                group.split(GROUP_SEPARATOR).collect::<Vec<_>>().join(" › ")
            }
        };
        let export_tip = if self.category.is_empty() {
            "Export every command to a file".to_owned()
        } else {
            format!("Export the {} commands to a file", self.category)
        };
        let json_path = mods.join(COMMANDS_FILE);
        let mods_tip = format!("Mods folder: {}\nChoose another", mods.display());

        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .px(px(24.))
            .pt(px(11.))
            .pb(px(10.))
            .border_b_1()
            .border_color(theme::panel_border())
            .child(
                div()
                    .flex_1()
                    .max_w(px(640.))
                    .child(Input::new(&self.search).cleanable(true)),
            )
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        parts::primary_button("dc-new", "New Command")
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.new_command(window, cx)
                            })),
                    )
                    .child(
                        toolbar_action(
                            "dc-import",
                            icons::CLOUD_DOWNLOAD,
                            "Import commands from another debug-commands.json",
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.import(cx))),
                    )
                    .child(
                        toolbar_action("dc-export", icons::CLOUD_UPLOAD, export_tip)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.export(cx))),
                    )
                    .child(
                        toolbar_action("dc-json", icons::JSON, "Open debug-commands.json")
                            .on_click(move |_, window, cx| {
                                crate::contrib::files::open_file(&json_path, true, window, cx)
                            }),
                    )
                    .child(
                        toolbar_action("dc-folder", icons::FOLDER_OPENED, mods_tip)
                            .on_click(|_, _, cx| choose_folder(cx)),
                    )
                    .child(
                        toolbar_action("dc-reload", icons::REFRESH, "Reload").on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.read_at = None;
                                this.folder = None;
                                cx.notify();
                            }),
                        ),
                    ),
            );

        let mut toc = vec![
            parts::list_row("dc-toc-all", !searching && self.category.is_empty(), false)
                .px(px(8.))
                .child(div().flex_1().child("All Commands"))
                .child(
                    div()
                        .text_size(px(11.))
                        .opacity(0.7)
                        .child(self.file.commands.len().to_string()),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.search.update(cx, |s, cx| s.set_value("", window, cx));
                    this.category.clear();
                    cx.notify();
                }))
                .into_any_element(),
        ];
        toc.extend(self.render_toc(&tree, 0, searching, cx));

        let mut list: Vec<AnyElement> = vec![
            div()
                .pt(px(16.))
                .pb(px(8.))
                .text_size(px(20.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(title)
                .into_any_element(),
        ];
        list.extend(self.render_editor(cx));
        if self.file.commands.is_empty() && self.problem.is_empty() {
            list.push(
                div()
                    .opacity(0.8)
                    .child(format!(
                        "No commands yet: add one, import some, or put a {COMMANDS_FILE} in this folder."
                    ))
                    .into_any_element(),
            );
        }
        if searching && shown.is_empty() {
            list.push(
                div()
                    .text_color(theme::description_foreground())
                    .child("No Commands Found")
                    .into_any_element(),
            );
        }
        for (group, commands) in groups {
            let heading = section_title(&group);
            let cards: Vec<AnyElement> = commands.iter().map(|c| self.render_card(c, cx)).collect();
            list.push(
                div()
                    .flex()
                    .flex_col()
                    .when(!heading.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(px(16.))
                                .mb(px(8.))
                                .text_size(px(12.))
                                .text_color(theme::description_foreground())
                                .child(heading.to_uppercase()),
                        )
                    })
                    .child(div().flex().flex_wrap().gap(px(10.)).children(cards))
                    .into_any_element(),
            );
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .child(header)
            .when(!self.problem.is_empty(), |d| {
                d.child(
                    div()
                        .px(px(24.))
                        .pt(px(6.))
                        .text_color(rgb(0xf48771))
                        .child(self.problem.clone()),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .pl(px(16.))
                    .child(
                        div()
                            .id("dc-toc")
                            .w(px(220.))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .py(px(8.))
                            .overflow_y_scroll()
                            .children(toc)
                            .child(div().flex_1())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .px(px(8.))
                                    .py(px(10.))
                                    .text_size(px(11.))
                                    .text_color(theme::description_foreground())
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(
                                        icon(icons::FOLDER, px(13.))
                                            .text_color(theme::description_foreground()),
                                    )
                                    .child(mods.display().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .id("dc-list")
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .pl(px(12.))
                            .pr(px(24.))
                            .pb(px(40.))
                            .children(list),
                    ),
            )
            .into_any_element()
    }
}

/// Searches every command from the command palette and runs the one picked.
fn pick_and_run(window: &mut Window, cx: &mut App) {
    let Some(folder) = mods_folder(cx) else {
        choose_folder(cx);
        return;
    };
    let (file, _) = read_file(&folder);
    if file.commands.is_empty() {
        output::log(cx, format!("No commands in {COMMANDS_FILE} yet."));
        return;
    }
    let items = file
        .commands
        .iter()
        .map(|c| QuickPickItem {
            label: c.name.clone().into(),
            keys: Some(c.group.clone().into()),
            keywords: vec![c.description.clone().into(), command_line(c).into()],
            run: RunCommand::with_arg("debugCommands.runId", c.id.clone()),
        })
        .collect();
    quick_input::show("Run which debug command?", items, window, cx);
}

pub fn activate(cx: &mut App) {
    crate::platform::menus::register(
        cx,
        crate::platform::menus::MenuEntry::new("view", "4_online", 3., "debugCommands.show")
            .title("Debug Commands (Bots and Scripts)")
            .in_submenu(crate::contrib::console::EMULATOR_MENU),
    );

    configuration::register(
        cx,
        Section {
            id: "debugCommands",
            title: "Debug Commands",
            order: 60,
            parent: None,
            settings: vec![
                Setting::new(
                    MODS_SETTING,
                    Kind::String,
                    json!(""),
                    "The Mods folder whose debug-commands.json the Debug page shows (Code Designer's: <repository>\\Mods).",
                )
.example(r#"C:\Projects\Mods"#)
                .browse(crate::platform::configuration::Browse::Folder)
                .common(),
            ],
        },
    );
    contributions::register_editor_type(cx, DEBUG_COMMANDS, |_, window, cx| {
        let view = cx.new(|cx| DebugCommandsPage::new(window, cx));
        cx.set_global(Page(Some(view.downgrade())));
        EditorInstance::new(view)
    });
    let entries = [
        Command::new(
            "debugCommands.show",
            "Debug Commands (Bots and Scripts)",
            show,
        )
        .category("Run"),
        Command::new("debugCommands.run", "Run Debug Command...", pick_and_run)
            .category("Debug Commands"),
        Command::with_arg(
            "debugCommands.runId",
            "Run a Debug Command",
            |arg, window, cx| {
                let Some(folder) = mods_folder(cx) else {
                    return;
                };
                let (file, _) = read_file(&folder);
                if let Some(c) =
                    arg.and_then(|id| file.commands.iter().find(|c| c.id == id.as_ref()))
                {
                    run(c, window, cx);
                }
            },
        )
        .category("Debug Commands")
        .hidden(),
        Command::new("debugCommands.new", "New Debug Command...", |window, cx| {
            on_page(window, cx, |page, window, cx| page.new_command(window, cx))
        })
        .category("Debug Commands"),
        Command::new(
            "debugCommands.import",
            "Import Debug Commands...",
            |window, cx| on_page(window, cx, |page, _, cx| page.import(cx)),
        )
        .category("Debug Commands"),
        Command::new(
            "debugCommands.export",
            "Export Debug Commands...",
            |window, cx| on_page(window, cx, |page, _, cx| page.export(cx)),
        )
        .category("Debug Commands"),
        Command::new(
            "debugCommands.chooseFolder",
            "Choose the Mods Folder...",
            |_, cx| choose_folder(cx),
        )
        .category("Debug Commands"),
    ];
    for command in entries {
        commands::register(cx, command);
    }
}
