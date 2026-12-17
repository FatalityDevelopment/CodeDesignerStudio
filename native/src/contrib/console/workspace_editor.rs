//! The console workspace editor (`web/src/contrib/console/workspaceEditor.tsx`): a .cdps2 (.cdn64, .cdsnes...)
//! file as a form: how the emulator starts, the game, firmware, memory cards and other media, controller bindings
//! and the editors to open. Changes are saved to the file as they are made; Edit as JSON opens the text. Opening
//! one makes it the workspace F5 starts.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::SystemTime,
};

use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};
use serde_json::{Value, json};

use super::{
    target::{self, State},
    workspace::{self, LAYOUT_EDITORS, Workspace},
};
use crate::{
    base::icons::{self, Glyph, icon},
    contrib::packs,
    platform::{commands, contributions::EditorInput, dialogs, output},
    theme,
    workbench::parts,
};

pub const WORKSPACE_EDITOR: &str = "console.workspace";

pub fn input(path: &Path) -> EditorInput {
    EditorInput {
        type_id: WORKSPACE_EDITOR,
        resource: path.display().to_string().into(),
        title: path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into(),
        icon: icons::GAME,
        description: Some(path.display().to_string().into()),
    }
}

/// What a text field edits.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Field {
    Name,
    Program,
    Game,
    Firmware(String),
    Storage(String),
}

pub struct WorkspaceEditor {
    focus: FocusHandle,
    path: PathBuf,
    workspace: Option<Workspace>,
    problems: Vec<String>,
    /// When the file was last read or written here, to notice edits made elsewhere (Edit as JSON).
    seen: Option<SystemTime>,
    fields: HashMap<Field, (Entity<InputState>, Subscription)>,
    args: Option<(Entity<TextareaState>, Subscription)>,
    /// Set while values are put into the fields, so their change events are not saved back.
    loading: bool,
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl WorkspaceEditor {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            focus: cx.focus_handle(),
            path,
            workspace: None,
            problems: Vec::new(),
            seen: None,
            fields: HashMap::new(),
            args: None,
            loading: false,
        };
        this.load(window, cx);
        this
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.seen = modified(&self.path);
        match workspace::read(&self.path) {
            Ok(w) => {
                self.problems.clear();
                workspace::set_active(&self.path, w.clone(), cx);
                self.workspace = Some(w);
                self.fill_fields(window, cx);
            }
            Err(p) => {
                self.problems = p;
                self.workspace = None;
            }
        }
        cx.notify();
    }

    /// Puts the workspace's values into the text fields (made as needed).
    fn fill_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.clone() else {
            return;
        };
        self.loading = true;
        let mut wanted = vec![
            (Field::Name, w.name()),
            (Field::Program, w.program()),
            (Field::Game, w.game().unwrap_or_default()),
        ];
        for name in self.firmware_names(&w, cx) {
            let v = w
                .table("firmware")
                .into_iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v)
                .unwrap_or_default();
            wanted.push((Field::Firmware(name), v));
        }
        for slot in self.slots(&w, cx) {
            let v = w
                .table("storage")
                .into_iter()
                .find(|(k, _)| *k == slot)
                .map(|(_, v)| v)
                .unwrap_or_default();
            wanted.push((Field::Storage(slot), v));
        }
        for (field, value) in wanted {
            let state = match self.fields.get(&field) {
                Some((s, _)) => s.clone(),
                None => {
                    let s = cx.new(|cx| InputState::new(window, cx).placeholder("(none)"));
                    let f = field.clone();
                    let sub = cx.subscribe_in(&s, window, move |this, s, e: &InputEvent, _, cx| {
                        if matches!(e, InputEvent::Change) && !this.loading {
                            let text = s.read(cx).value().to_string();
                            this.edit_field(&f, text, cx);
                        }
                    });
                    self.fields.insert(field.clone(), (s.clone(), sub));
                    s
                }
            };
            if state.read(cx).value() != value.as_str() {
                state.update(cx, |s, cx| s.set_value(value, window, cx));
            }
        }
        let args = w.args().join("\n");
        match &self.args {
            Some((s, _)) => {
                if s.read(cx).value() != args.as_str() {
                    s.update(cx, |s, cx| s.set_value(args, window, cx));
                }
            }
            None => {
                let s = cx.new(|cx| {
                    let mut s = TextareaState::new(window, cx).auto_grow(3, 12);
                    s.set_value(args, window, cx);
                    s
                });
                let sub = cx.subscribe_in(&s, window, |this, s, e: &InputEvent, _, cx| {
                    if matches!(e, InputEvent::Change) && !this.loading {
                        let lines: Vec<Value> = s
                            .read(cx)
                            .value()
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(|l| json!(l))
                            .collect();
                        this.change(cx, |w| w.set_emulator("args", Value::Array(lines)));
                    }
                });
                self.args = Some((s, sub));
            }
        }
        self.loading = false;
    }

    fn pack(&self, w: &Workspace, cx: &App) -> Option<std::sync::Arc<packs::Pack>> {
        packs::packs(cx)
            .into_iter()
            .find(|p| p.console_id == w.console())
    }

    fn firmware_names(&self, w: &Workspace, cx: &App) -> Vec<String> {
        let mut names: Vec<String> = self
            .pack(w, cx)
            .map(|p| p.firmware.iter().map(|f| f.name.clone()).collect())
            .unwrap_or_default();
        for (k, _) in w.table("firmware") {
            if !names.contains(&k) {
                names.push(k);
            }
        }
        names
    }

    /// Whether the running console is this workspace's.
    fn running_this(&self, w: &Workspace, cx: &App) -> bool {
        target::console(cx).is_some_and(|c| c.state == State::Connected)
            && target::description(cx)
                .and_then(|d| d.system.as_ref())
                .is_some_and(|s| s.id == w.console())
    }

    fn slots(&self, w: &Workspace, cx: &App) -> Vec<String> {
        let mut slots: Vec<String> = if self.running_this(w, cx) {
            target::description(cx)
                .map(|d| d.storage.iter().map(|s| s.id.clone()).collect())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        for (k, _) in w.table("storage") {
            if !slots.contains(&k) {
                slots.push(k);
            }
        }
        slots
    }

    /// Changes the workspace and saves it.
    fn change(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Workspace)) {
        let Some(w) = self.workspace.as_mut() else {
            return;
        };
        f(w);
        let w = w.clone();
        if let Err(e) = workspace::write(&self.path, &w, cx) {
            output::log(cx, format!("[error] Saving {}: {e}", self.path.display()));
        }
        self.seen = modified(&self.path);
        cx.notify();
    }

    fn edit_field(&mut self, field: &Field, text: String, cx: &mut Context<Self>) {
        let value = Some(text.clone()).filter(|t| !t.is_empty());
        self.change(cx, |w| match field {
            Field::Name => w.set("name", json!(text)),
            Field::Program => w.set_emulator("program", json!(text)),
            Field::Game => w.set("game", value.map(Value::String).unwrap_or(Value::Null)),
            Field::Firmware(name) => w.set_entry("firmware", name, value),
            Field::Storage(slot) => w.set_entry("storage", slot, value),
        });
    }

    /// Browse...: a file (or folder) for a field, kept relative to the workspace when inside its folder.
    fn browse(
        &mut self,
        field: Field,
        title: String,
        folders: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: !folders,
                directories: folders,
                multiple: false,
                prompt: Some(title.into()),
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(picked) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let kept = workspace::to_workspace_path(&this.path, &picked.display().to_string());
                this.set_field(field, kept, window, cx);
            });
        })
        .detach();
    }

    fn set_field(
        &mut self,
        field: Field,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit_field(&field, value.clone(), cx);
        self.loading = true;
        if let Some((s, _)) = self.fields.get(&field) {
            s.update(cx, |s, cx| s.set_value(value, window, cx));
        }
        self.loading = false;
    }

    fn path_row(
        &self,
        label: String,
        field: Field,
        title: String,
        folders: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = format!("{field:?}");
        let Some((state, _)) = self.fields.get(&field) else {
            return div().into_any_element();
        };
        let has_value = !state.read(cx).value().is_empty();
        let (f1, f2, f3, t1, t2) = (field.clone(), field.clone(), field, title.clone(), title);
        row(label)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().min_w_0().child(Input::new(state).small()))
                    .child(
                        secondary_button(format!("browse-{id}"), "Browse…").on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.browse(f1.clone(), t1.clone(), false, window, cx)
                            },
                        )),
                    )
                    .when(folders, |d| {
                        d.child(
                            secondary_button(format!("folder-{id}"), "Folder…")
                                .tooltip(|w, cx| {
                                    Tooltip::new(
                                        "A folder of saves, as PCSX2's folder memory cards",
                                    )
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.browse(
                                        f2.clone(),
                                        format!("{t2} (a folder)"),
                                        true,
                                        window,
                                        cx,
                                    )
                                })),
                        )
                    })
                    .when(!has_value, |d| d.child(div().w(px(22.)).flex_none()))
                    .when(has_value, |d| {
                        d.child(
                            parts::action_button(format!("clear-{id}"), icons::CLOSE)
                                .tooltip(|w, cx| Tooltip::new("Clear").build(w, cx))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.set_field(f3.clone(), String::new(), window, cx)
                                })),
                        )
                    }),
            )
            .into_any_element()
    }
}

fn row(label: String) -> gpui_kit::Div {
    div().flex().items_center().gap(px(12.)).child(
        div()
            .w(px(140.))
            .flex_none()
            .text_color(theme::description_foreground())
            .child(label),
    )
}

fn secondary_button(
    id: impl Into<SharedString>,
    label: &'static str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id.into())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .py(px(3.))
        .px(px(11.))
        .rounded(px(2.))
        .bg(rgb(0x3a3d41))
        .text_color(theme::foreground())
        .hover(|s| s.bg(rgb(0x45494e)))
        .cursor_pointer()
        .child(label)
}

fn icon_button(
    id: &'static str,
    glyph: Glyph,
    label: &'static str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .py(px(3.))
        .px(px(11.))
        .rounded(px(2.))
        .bg(rgb(0x3a3d41))
        .text_color(theme::foreground())
        .hover(|s| s.bg(rgb(0x45494e)))
        .cursor_pointer()
        .child(icon(glyph, px(14.)))
        .child(label)
}

/// A section card: a header with its icon and title, then its rows.
fn card(glyph: Glyph, title: &'static str, note: Option<&'static str>) -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.))
        .p(px(14.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgba(0xffffff1a))
        .bg(theme::editor_widget_bg())
        .overflow_hidden()
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon(glyph, px(16.)))
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(title),
                )
                .when_some(note, |d, n| {
                    d.child(div().text_color(theme::description_foreground()).child(n))
                }),
        )
}

fn checkbox(
    id: SharedString,
    checked: bool,
    on_change: impl Fn(bool, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .size(px(18.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .bg(theme::input_bg())
        .border_1()
        .border_color(theme::input_border())
        .hover(|s| s.border_color(theme::focus_border()))
        .when(checked, |d| d.child(icon(icons::CHECK, px(16.))))
        .on_click(move |_, _, cx| on_change(!checked, cx))
}

impl Focusable for WorkspaceEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for WorkspaceEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Edited as JSON (or elsewhere): read it again.
        if modified(&self.path) != self.seen {
            self.load(window, cx);
        }
        let path = self.path.clone();
        let page = div()
            .id("workspace-editor")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground());
        let inner = div()
            .flex()
            .flex_col()
            .gap(px(14.))
            .max_w(px(860.))
            .mx_auto()
            .px(px(24.))
            .py(px(18.));

        if !self.problems.is_empty() || self.workspace.is_none() {
            let p = path.clone();
            return page
                .child(
                    inner
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(workspace::title(&path)),
                        )
                        .children(self.problems.iter().map(|p| {
                            div()
                                .flex()
                                .gap(px(6.))
                                .text_color(rgb(0xf48771))
                                .child(icon(icons::ERROR, px(14.)))
                                .child(p.clone())
                        }))
                        .child(
                            div().flex().child(
                                parts::primary_button("ws-json", "Edit as JSON")
                                    .cursor_pointer()
                                    .on_click(move |_, window, cx| {
                                        crate::contrib::files::open_as_text(&p, window, cx)
                                    }),
                            ),
                        ),
                )
                .into_any_element();
        }
        let w = self.workspace.clone().expect("loaded");
        let pack = self.pack(&w, cx);
        let console_name = pack
            .as_ref()
            .map(|p| p.console_name.clone())
            .unwrap_or_else(|| w.console());
        let is_active = workspace::active(cx).is_some_and(|(p, _)| p == path);
        let running_this = self.running_this(&w, cx);

        // The title row: the name, the console, Start / Stop, Save Current Setup, Edit as JSON.
        let mut title = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .w(px(280.))
                    .when_some(self.fields.get(&Field::Name), |d, (s, _)| {
                        d.child(Input::new(s).appearance(false).text_size(px(20.)))
                    }),
            )
            .child(
                div()
                    .text_color(theme::description_foreground())
                    .child(format!(
                        "{console_name}{}",
                        if is_active {
                            " · active (F5 starts it)"
                        } else {
                            ""
                        }
                    )),
            )
            .child(div().flex_1());
        title = title.child(if running_this {
            icon_button("ws-stop", icons::DEBUG_STOP, "Stop")
                .on_click(|_, window, cx| commands::execute("console.stop", window, cx))
                .into_any_element()
        } else {
            let p = path.clone();
            parts::primary_button("ws-start", "Start")
                .cursor_pointer()
                .on_click(move |_, window, cx| workspace::start(&p, window, cx))
                .into_any_element()
        });
        title = title
            .child(
                icon_button("ws-save", icons::SAVE, "Save Current Setup")
                    .when(!running_this, |d| d.opacity(0.5))
                    .tooltip(|w, cx| {
                        Tooltip::new(
                            "Save the cards in the slots and the open editors into this workspace",
                        )
                        .build(w, cx)
                    })
                    .on_click(move |_, _, cx| {
                        if running_this {
                            workspace::save_setup(cx)
                        }
                    }),
            )
            .child({
                let p = path.clone();
                icon_button("ws-json", icons::JSON, "Edit as JSON").on_click(
                    move |_, window, cx| crate::contrib::files::open_as_text(&p, window, cx),
                )
            });

        // Emulator.
        let mut emulator = card(icons::DEBUG_ALT, "Emulator", None);
        if let Some(p) = pack.as_ref().filter(|p| !p.emulators.is_empty()) {
            let current = w.emulator_id();
            let mut choices = div().flex().gap(px(4.));
            if current.is_none() {
                choices = choices.child(segment("ws-emu-custom".into(), "Custom".into(), true));
            }
            for e in &p.emulators {
                let e2 = e.clone();
                choices = choices.child(
                    segment(
                        format!("ws-emu-{}", e.id).into(),
                        e.name.clone().into(),
                        current.as_deref() == Some(&e.id),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let mut next = workspace::workspace_emulator(&e2);
                        this.change(cx, |w| {
                            if let Some(cwd) = w.cwd() {
                                next["cwd"] = json!(cwd);
                            }
                            w.set("emulator", next);
                        });
                        this.fill_fields(window, cx);
                    })),
                );
            }
            emulator = emulator.child(row("Emulator".into()).child(choices));
        }
        emulator = emulator
            .child(self.path_row("Program".into(), Field::Program, "Choose the emulator".into(), false, cx))
            .child(
                row("Arguments".into()).items_start().child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .when_some(self.args.as_ref(), |d, (s, _)| {
                            d.child(
                                div()
                                    .rounded(px(2.))
                                    .border_1()
                                    .border_color(theme::input_border())
                                    .bg(theme::input_bg())
                                    .child(Textarea::new(s).appearance(false)),
                            )
                        })
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::description_foreground())
                                .child("One per line. ${game}, ${bios}, ${nvram}, ${firmware:<name>} and ${workspaceDir} come from this workspace; ${portFile} is where the emulator reports its debug port."),
                        ),
                ),
            );

        // Game and firmware.
        let mut game = card(icons::GAME, "Game and firmware", None).child(self.path_row(
            "Game".into(),
            Field::Game,
            format!("Choose the {console_name} game"),
            false,
            cx,
        ));
        for name in self.firmware_names(&w, cx) {
            let title = pack
                .as_ref()
                .and_then(|p| p.firmware.iter().find(|f| f.name == name))
                .map(|f| f.title.clone())
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| format!("Choose the {name}"));
            let label = if name.eq_ignore_ascii_case("bios") {
                "BIOS".to_owned()
            } else {
                name.clone()
            };
            game = game.child(self.path_row(label, Field::Firmware(name), title, false, cx));
        }
        game = game.child(
            div()
                .text_size(px(12.))
                .text_color(theme::description_foreground())
                .child("BIOS and firmware are never shipped with Code Designer: use dumps from your own console."),
        );

        // Memory cards and storage.
        let d = target::description(cx).cloned();
        let slots = self.slots(&w, cx);
        let mut storage = card(
            icons::SAVE,
            "Memory cards and storage",
            Some("inserted when the emulator starts"),
        );
        if slots.is_empty() {
            storage = storage.child(
                div()
                    .text_color(theme::description_foreground())
                    .child("None yet. Start the emulator, set up cards in Console Setup, then Save Current Setup."),
            );
        }
        for slot in slots {
            let described = d
                .as_ref()
                .and_then(|d| d.storage.iter().find(|s| s.id == slot));
            let label = described
                .map(|s| s.name.clone())
                .unwrap_or_else(|| slot.clone());
            let folders =
                described.is_none_or(|s| s.formats.iter().any(|f| f.extensions.is_empty()));
            storage = storage.child(self.path_row(
                label,
                Field::Storage(slot.clone()),
                format!("Choose the card for {slot}"),
                folders,
                cx,
            ));
        }

        // Controllers and layout.
        let ports: Vec<String> = w.controllers().keys().cloned().collect();
        let layout = w.layout();
        let mut editors = div().flex().items_center().gap(px(14.)).child(
            div()
                .text_color(theme::description_foreground())
                .child("Open after starting:"),
        );
        for (id, name, _, _) in LAYOUT_EDITORS {
            let on = layout.iter().any(|l| l == id);
            let this = cx.entity().downgrade();
            editors = editors.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(checkbox(
                        format!("ws-layout-{id}").into(),
                        on,
                        move |checked, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.change(cx, |w| {
                                    let mut next = w.layout();
                                    next.retain(|l| l != id);
                                    if checked {
                                        next.push(id.to_owned());
                                    }
                                    let ordered: Vec<&str> = LAYOUT_EDITORS
                                        .iter()
                                        .map(|(i, ..)| *i)
                                        .filter(|i| next.iter().any(|n| n == i))
                                        .collect();
                                    w.set("layout", json!({ "editors": ordered }));
                                })
                            });
                        },
                    ))
                    .child(name),
            );
        }
        let controllers = card(icons::SETTINGS_GEAR, "Controllers and layout", None)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(if ports.is_empty() {
                        "Default bindings.".to_owned()
                    } else {
                        format!("Bindings for {}, saved here.", ports.join(", "))
                    })
                    .child(
                        div()
                            .id("ws-controllers")
                            .text_color(theme::text_link())
                            .when(!running_this, |d| d.opacity(0.5))
                            .when(running_this, |d| {
                                d.cursor_pointer().hover(|s| s.underline())
                            })
                            .child("Change in Console Setup")
                            .on_click(move |_, window, cx| {
                                if running_this {
                                    commands::execute_with(
                                        "console.setup",
                                        Some("controllers".into()),
                                        window,
                                        cx,
                                    )
                                }
                            }),
                    )
                    .when(!running_this, |d| {
                        d.child(
                            div()
                                .text_color(theme::description_foreground())
                                .child("(while it runs)"),
                        )
                    }),
            )
            .child(editors);

        let mismatch = workspace::workspace_console(&path).filter(|c| *c != w.console());
        page.child(
            inner
                .child(title)
                .child(emulator)
                .child(game)
                .child(storage)
                .child(controllers)
                .when_some(mismatch, |d, c| {
                    d.child(
                        div()
                            .text_color(theme::description_foreground())
                            .child(format!(
                                "This file's extension is for {c}, but it says \"{}\".",
                                w.console()
                            )),
                    )
                }),
        )
        .into_any_element()
    }
}

fn segment(id: SharedString, label: SharedString, on: bool) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .px(px(10.))
        .py(px(3.))
        .rounded(px(2.))
        .cursor_pointer()
        .when(on, |d| {
            d.bg(theme::button_bg()).text_color(theme::button_fg())
        })
        .when(!on, |d| d.bg(rgb(0x3a3d41)).hover(|s| s.bg(rgb(0x45494e))))
        .child(label)
}
