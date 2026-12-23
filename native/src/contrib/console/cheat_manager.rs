//! The Cheat Manager (`web/src/contrib/console/cheatManager.tsx`), as Code Designer's Cheat List window: the game's
//! cheat lists; each cheat ticked on or off, with its name, section, source (raw codes and Code Designer Script,
//! compiled as you type) and notes; Compile, Send (once, as memory writes, or to the emulator's cheat engine, where
//! the ticked cheats hold every frame) and Save .bin. Check Conflicts says which ticked cheats write the same memory.

use std::time::Duration;

use gpui_kit::{
    App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, PromptLevel, Render, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Task, Window,
    component::Sizable,
    component::input::{Input, InputEvent, InputState, Textarea, TextareaState},
    component::menu::{DropdownMenu, PopupMenuItem},
    div,
    prelude::FluentBuilder,
    px, relative, rgb,
};

use super::{
    cheats::{self, Cheat, CheatList},
    conflicts, target,
};
use crate::{
    base::{
        icons::{self, Glyph, icon},
        storage,
    },
    platform::{dialogs, notifications},
    theme,
    workbench::quick_input,
};

pub const CHEAT_MANAGER: &str = "console.cheatManager";

#[derive(Clone, Copy, PartialEq)]
enum Busy {
    None,
    Compile,
    Send,
    Save,
    Check,
}

/// The cheat the fields hold: its list's file, its place there, and what it says (None: the list has none there).
/// Its place changes when something else (the chat, the Cheats view) adds or removes cheats.
#[derive(Clone, Debug, PartialEq)]
struct Loaded {
    file: String,
    index: usize,
    cheat: Option<Cheat>,
}

impl Loaded {
    /// Where its cheat is in the list now; None when it was removed or changed.
    fn place(&self, cheats: &[Cheat]) -> Option<usize> {
        let Some(held) = &self.cheat else {
            return cheats.get(self.index).is_none().then_some(self.index);
        };
        // Ticking a cheat does not change what the fields hold.
        let is_held = |c: &Cheat| {
            (&c.name, &c.section, &c.notes, &c.source)
                == (&held.name, &held.section, &held.notes, &held.source)
        };
        match cheats.get(self.index) {
            Some(c) if is_held(c) => Some(self.index),
            _ => cheats.iter().position(is_held),
        }
    }
}

pub struct CheatManager {
    focus: FocusHandle,
    selected: usize,
    loaded: Option<Loaded>,
    name: Entity<InputState>,
    section: Entity<InputState>,
    notes: Entity<InputState>,
    source: Entity<TextareaState>,
    filter: Entity<InputState>,
    paste: Entity<TextareaState>,
    paste_open: bool,
    once: bool,
    busy: Busy,
    engine_on: bool,
    message: Option<(String, bool)>,
    compiling: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy)]
enum Field {
    Name,
    Section,
    Notes,
    Source,
}

impl CheatManager {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let name = input("Cheat name", window, cx);
        let section = input("Section", window, cx);
        let notes = input("Description", window, cx);
        let filter = input("Filter…", window, cx);
        let source = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(8, 24)
                .placeholder("20123456 000003E8\n(raw codes and Code Designer Script)")
        });
        let paste = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 14)
                .placeholder("#Infinite Health\n20123456 000003E8\n\n[Max Ammo]\n20789ABC 000001F4")
        });
        let mut subscriptions = Vec::new();
        for (entity, field) in [
            (&name, Field::Name),
            (&section, Field::Section),
            (&notes, Field::Notes),
        ] {
            subscriptions.push(
                cx.subscribe(entity, move |this, input, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change) {
                        let value = input.read(cx).value().to_string();
                        this.edit(field, value, cx);
                    }
                }),
            );
        }
        subscriptions.push(cx.subscribe(&source, |this, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                this.edit(Field::Source, value, cx);
            }
        }));
        subscriptions.push(cx.subscribe(&filter, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        }));
        cheats::ensure_loaded(cx);
        let mut this = Self {
            focus: cx.focus_handle(),
            selected: 0,
            loaded: None,
            name,
            section,
            notes,
            source,
            filter,
            paste,
            paste_open: false,
            once: storage::get_string("cheatManager.mode").as_deref() == Some("once"),
            busy: Busy::None,
            engine_on: false,
            message: None,
            compiling: None,
            _subscriptions: subscriptions,
        };
        this.check_engine(cx);
        this
    }

    fn entry(cx: &App) -> Option<cheats::ListFile> {
        cheats::active(cx).cloned()
    }

    /// Puts the selected cheat in the fields (when another cheat or list is selected).
    fn load_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry = Self::entry(cx);
        if let (Some(entry), Some(loaded)) = (&entry, &mut self.loaded)
            && loaded.file == entry.file
            && loaded.index == self.selected
            && let Some(place) = loaded.place(&entry.list.cheats)
        {
            // The same cheat, perhaps elsewhere in the list.
            loaded.index = place;
            self.selected = place;
            return;
        }
        let count = entry.as_ref().map_or(0, |e| e.list.cheats.len());
        self.selected = self.selected.min(count.saturating_sub(1));
        let loaded = entry.map(|e| Loaded {
            cheat: e.list.cheats.get(self.selected).cloned(),
            file: e.file,
            index: self.selected,
        });
        let cheat = loaded
            .as_ref()
            .and_then(|l| l.cheat.clone())
            .unwrap_or_default();
        // The fields change below: what they say is not an edit.
        self.loaded = None;
        self.name
            .update(cx, |s, cx| s.set_value(cheat.name.clone(), window, cx));
        self.section.update(cx, |s, cx| {
            s.set_value(cheat.section.clone().unwrap_or_default(), window, cx)
        });
        self.notes.update(cx, |s, cx| {
            s.set_value(cheat.notes.clone().unwrap_or_default(), window, cx)
        });
        self.source
            .update(cx, |s, cx| s.set_value(cheat.source.clone(), window, cx));
        self.loaded = loaded;
        self.compile_selected(cx);
    }

    fn update_list(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut CheatList)) {
        let Some(mut entry) = Self::entry(cx) else {
            return;
        };
        change(&mut entry.list);
        cheats::put_list(cx, &entry.file, entry.list);
    }

    fn edit(&mut self, field: Field, value: String, cx: &mut Context<Self>) {
        // Only the cheat the fields hold is changed, wherever it is now: one changed or removed elsewhere is shown
        // again first.
        let Some(entry) = Self::entry(cx) else {
            return;
        };
        let Some(index) = self
            .loaded
            .as_ref()
            .filter(|l| l.file == entry.file && l.cheat.is_some())
            .and_then(|l| l.place(&entry.list.cheats))
        else {
            return;
        };
        let some = |v: String| (!v.trim().is_empty()).then_some(v);
        self.update_list(cx, |list| {
            if let Some(c) = list.cheats.get_mut(index) {
                match field {
                    Field::Name => c.name = value,
                    Field::Section => c.section = some(value),
                    Field::Notes => c.notes = some(value),
                    Field::Source => c.source = value,
                }
            }
        });
        self.selected = index;
        let cheat = Self::entry(cx).and_then(|e| e.list.cheats.get(index).cloned());
        if let Some(loaded) = &mut self.loaded {
            loaded.index = index;
            loaded.cheat = cheat;
        }
        if matches!(field, Field::Source) {
            self.compile_selected(cx);
        }
    }

    /// Compiles the selected cheat a moment after it changes, for its codes and its dot.
    fn compile_selected(&mut self, cx: &mut Context<Self>) {
        let Some(source) = Self::entry(cx)
            .and_then(|e| e.list.cheats.get(self.selected).map(|c| c.source.clone()))
            .filter(|s| !s.trim().is_empty())
        else {
            return;
        };
        self.compiling = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            let _ = this.update(cx, |_, cx| {
                let weak = cx.entity().downgrade();
                cheats::compile(cx, source, move |_, cx| {
                    let _ = weak.update(cx, |_, cx| cx.notify());
                });
            });
        }));
    }

    fn check_engine(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = Self::entry(cx) else {
            self.engine_on = false;
            return;
        };
        let weak = cx.entity().downgrade();
        cheats::engine_holds(cx, cheats::engine_name(&entry.list), move |on, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.engine_on = on;
                cx.notify();
            });
        });
    }

    fn say(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.message = Some((text.into(), error));
        cx.notify();
    }

    fn select(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = index;
        self.load_selected(window, cx);
        cx.notify();
    }

    fn new_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let game = cheats::game_key(cx);
        let suggested = if game == "unknown" {
            "Cheats".to_owned()
        } else {
            format!("{game} cheats")
        };
        let weak = cx.entity().downgrade();
        quick_input::prompt_with(
            "New cheat list: its name",
            suggested,
            move |title, window, cx| {
                if title.trim().is_empty() {
                    return;
                }
                cheats::create_list(cx, title.trim());
                let _ = weak.update(cx, |this, cx| this.select(0, window, cx));
            },
            window,
            cx,
        );
    }

    fn rename_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = Self::entry(cx) else { return };
        quick_input::prompt_with(
            "Rename cheat list",
            entry.list.title.clone(),
            move |title, _, cx| {
                if title.trim().is_empty() {
                    return;
                }
                let mut list = entry.list.clone();
                list.title = title.trim().to_owned();
                cheats::put_list(cx, &entry.file, list);
            },
            window,
            cx,
        );
    }

    fn delete_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = Self::entry(cx) else { return };
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Delete the cheat list \"{}\"?", entry.list.title),
            Some(&format!(
                "Its {} and its file are deleted.",
                cheats::plural(entry.list.cheats.len(), "cheat")
            )),
            &["Delete", "Cancel"],
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                cheats::delete_list(cx, &entry.file);
                this.select(0, window, cx);
            });
        })
        .detach();
    }

    fn add_cheat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cheats::add_cheats(
            cx,
            vec![Cheat {
                name: "New cheat".into(),
                enabled: true,
                ..Default::default()
            }],
        );
        let last = Self::entry(cx)
            .map(|e| e.list.cheats.len().saturating_sub(1))
            .unwrap_or(0);
        self.select(last, window, cx);
        self.name.update(cx, |s, cx| s.focus(window, cx));
    }

    fn remove_cheat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.selected;
        let Some((file, cheat)) =
            Self::entry(cx).and_then(|e| Some((e.file, e.list.cheats.get(index)?.clone())))
        else {
            return;
        };
        self.update_list(cx, |list| {
            list.cheats.remove(index);
        });
        self.loaded = None;
        let count = Self::entry(cx).map(|e| e.list.cheats.len()).unwrap_or(0);
        self.select(index.min(count.saturating_sub(1)), window, cx);
        let name = if cheat.name.is_empty() {
            "Untitled"
        } else {
            &cheat.name
        };
        let text = format!("Deleted the cheat \"{name}\".");
        let game = cheats::loaded_game(cx);
        let weak = cx.entity().downgrade();
        notifications::with_action(cx, text, "Undo", move |window, cx| {
            if !cheats::restore_cheat(cx, &game, &file, index, cheat.clone()) {
                notifications::error(
                    cx,
                    format!(
                        "\"{}\" could not be put back: its list is not open.",
                        cheat.name
                    ),
                    target::OUTPUT_CHANNEL,
                );
                return;
            }
            let _ = weak.update(cx, |this, cx| {
                if Self::entry(cx).is_some_and(|e| e.file == file) {
                    this.loaded = None;
                    this.select(index, window, cx);
                }
            });
        });
    }

    fn paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pasted = cheats::parse_pasted(&self.paste.read(cx).value());
        if pasted.is_empty() {
            self.say("No codes found: put each cheat's name (#Name, [Name] or a plain line) above its codes.", true, cx);
            return;
        }
        let n = pasted.len();
        cheats::add_cheats(cx, pasted);
        self.paste.update(cx, |s, cx| s.set_value("", window, cx));
        self.paste_open = false;
        self.loaded = None;
        self.say(format!("Added {}.", cheats::plural(n, "cheat")), false, cx);
    }

    /// Compiles each ticked cheat on its own and says which of them write the same memory.
    fn check_conflicts(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = Self::entry(cx) else { return };
        if self.busy != Busy::None {
            return;
        }
        self.busy = Busy::Check;
        self.message = None;
        cx.notify();
        let cheats: Vec<Cheat> = entry
            .list
            .cheats
            .into_iter()
            .filter(|c| c.enabled && !c.source.trim().is_empty())
            .collect();
        type Found = Vec<(String, conflicts::Writes)>;
        fn step(
            cx: &mut App,
            mut rest: std::vec::IntoIter<Cheat>,
            mut found: Found,
            weak: gpui_kit::WeakEntity<CheatManager>,
        ) {
            let Some(cheat) = rest.next() else {
                let pointers = found.iter().filter(|(_, w)| w.pointers > 0).count();
                let pairs = conflicts::find(&found);
                let text = conflicts::summary(&pairs, pointers, found.len());
                let clash = !pairs.is_empty();
                let _ = weak.update(cx, |this, cx| {
                    this.busy = Busy::None;
                    this.say(text, clash, cx);
                });
                return;
            };
            cheats::compile(cx, cheat.source.clone(), move |r, cx| {
                if r.errors {
                    let line = r.first_error().map(|d| d.line).unwrap_or(1);
                    let _ = weak.update(cx, |this, cx| {
                        this.busy = Busy::None;
                        this.say(
                            format!(
                                "\"{}\" did not compile (line {line}), so nothing was checked.",
                                cheat.name
                            ),
                            true,
                            cx,
                        );
                    });
                    return;
                }
                found.push((cheat.name, conflicts::writes(&r.code_list(), 0x01ff_ffff)));
                step(cx, rest, found, weak);
            });
        }
        let weak = cx.entity().downgrade();
        step(cx, cheats.into_iter(), Vec::new(), weak);
    }

    fn run(&mut self, what: Busy, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = Self::entry(cx) else { return };
        if self.busy != Busy::None {
            return;
        }
        self.busy = what;
        self.message = None;
        cx.notify();
        let enabled = entry.list.cheats.iter().filter(|c| c.enabled).count();
        let once = self.once;
        let list = entry.list.clone();
        let weak = cx.entity().downgrade();
        let dir = cheats::cheats_dir(cx);
        let window_handle = window.window_handle();
        cheats::list_codes(cx, entry.list, move |result, cx| {
            let codes = match result {
                Ok(codes) => codes,
                Err((cheat, r)) => {
                    let d = r.first_error().cloned();
                    let _ = weak.update(cx, |this, cx| {
                        this.busy = Busy::None;
                        this.say(
                            format!(
                                "\"{}\" did not compile; line {}: {}",
                                cheat.name,
                                d.as_ref().map(|d| d.line).unwrap_or(1),
                                d.map(|d| d.message).unwrap_or_default()
                            ),
                            true,
                            cx,
                        );
                    });
                    return;
                }
            };
            let finish = {
                let weak = weak.clone();
                move |result: Result<String, String>, cx: &mut App| {
                    let _ = weak.update(cx, |this, cx| {
                        this.busy = Busy::None;
                        match result {
                            Ok(t) => this.say(t, false, cx),
                            Err(e) => this.say(e, true, cx),
                        }
                        this.check_engine(cx);
                    });
                }
            };
            match what {
                Busy::Compile => finish(
                    Ok(format!(
                        "{} on: {}.",
                        cheats::plural(enabled, "cheat"),
                        cheats::plural(codes.len(), "code")
                    )),
                    cx,
                ),
                Busy::Send if once => cheats::send_once(cx, codes, finish),
                Busy::Send => cheats::send_to_engine(cx, cheats::engine_name(&list), codes, finish),
                Busy::Save => {
                    let path = dialogs::prompt_for_new_path(cx, &dir, Some("cheats.bin"));
                    cx.spawn(async move |cx| {
                        let result = match path.await {
                            Ok(Ok(Some(path))) => {
                                std::fs::write(&path, cheats::codes_binary(&codes))
                                    .map(|_| {
                                        format!(
                                            "Saved {} to {}.",
                                            cheats::plural(codes.len(), "code"),
                                            path.display()
                                        )
                                    })
                                    .map_err(|e| e.to_string())
                            }
                            _ => Ok("Not saved.".into()),
                        };
                        let _ = window_handle.update(cx, |_, _, cx| finish(result, cx));
                    })
                    .detach();
                }
                Busy::None | Busy::Check => {}
            }
        });
    }
}

impl Focusable for CheatManager {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn tool(
    id: impl Into<SharedString>,
    glyph: Glyph,
    label: Option<String>,
    enabled: bool,
    active: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(gpui_kit::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(24.))
        .px(px(7.))
        .rounded(px(4.))
        .border_1()
        .border_color(if active {
            theme::focus_border()
        } else {
            theme::input_border()
        })
        .bg(if active {
            theme::button_bg()
        } else {
            theme::input_bg()
        })
        .when(active, |d| d.text_color(theme::button_fg()))
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::dropdown_border()))
        })
        .child(icon(glyph, px(14.)).when(active, |i| i.text_color(theme::button_fg())))
        .children(label)
}

fn tick(checked: bool, partly: bool) -> gpui_kit::Div {
    div()
        .size(px(15.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .bg(theme::input_bg())
        .border_1()
        .border_color(theme::input_border())
        .when(checked, |d| d.child(icon(icons::CHECK, px(13.))))
        .when(partly && !checked, |d| {
            d.child(div().w(px(7.)).h(px(2.)).bg(theme::foreground()))
        })
}

impl Render for CheatManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cheats::ensure_loaded(cx);
        let entry = Self::entry(cx);
        let lists: Vec<cheats::ListFile> = cheats::lists(cx).to_vec();
        let shown = match (&entry, &self.loaded) {
            (Some(e), Some(l)) => {
                l.file == e.file
                    && l.index == self.selected
                    && l.place(&e.list.cheats) == Some(self.selected)
            }
            (None, None) => true,
            _ => false,
        };
        if !shown {
            cx.defer_in(window, |this, window, cx| this.load_selected(window, cx));
        }
        let connected = target::is_connected(cx);
        let cheats_list: Vec<Cheat> = entry
            .as_ref()
            .map(|e| e.list.cheats.clone())
            .unwrap_or_default();
        let enabled = cheats_list.iter().filter(|c| c.enabled).count();
        let busy = self.busy;
        let once = self.once;

        // ── Toolbar ──
        let weak = cx.entity().downgrade();
        let list_label: SharedString = entry
            .as_ref()
            .map(|e| format!("{} ({})", e.list.title, e.list.cheats.len()))
            .unwrap_or_else(|| "No cheat lists".into())
            .into();
        let active_file = entry.as_ref().map(|e| e.file.clone()).unwrap_or_default();
        let picker = gpui_kit::component::button::Button::new("cm-list")
            .label(list_label)
            .dropdown_caret(true)
            .xsmall()
            .dropdown_menu(move |mut menu, _, _| {
                for l in &lists {
                    let file = l.file.clone();
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{} ({})", l.list.title, l.list.cheats.len()))
                            .checked(l.file == active_file)
                            .on_click(move |_, window, cx| {
                                cheats::set_active(cx, &file);
                                let _ = weak.update(cx, |this, cx| {
                                    this.select(0, window, cx);
                                    this.check_engine(cx);
                                });
                            }),
                    );
                }
                menu
            });
        let weak = cx.entity().downgrade();
        let mode = gpui_kit::component::button::Button::new("cm-mode")
            .label(if once {
                "Once (memory write)"
            } else {
                "Cheat engine (every frame)"
            })
            .dropdown_caret(true)
            .xsmall()
            .dropdown_menu(move |mut menu, _, _| {
                for (value, title) in [
                    (false, "Cheat engine (every frame)"),
                    (true, "Once (memory write)"),
                ] {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(title).checked(value == once).on_click(
                        move |_, _, cx| {
                            storage::set(
                                "cheatManager.mode",
                                if value { "once" } else { "engine" },
                            );
                            let _ = weak.update(cx, |this, cx| {
                                this.once = value;
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            });
        let has_list = entry.is_some();
        let idle = busy == Busy::None;
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(4.))
            .px(px(10.))
            .py(px(6.))
            .border_b_1()
            .border_color(theme::widget_border())
            .child(picker)
            .child(
                tool(
                    "cm-new-list",
                    icons::NEW_FILE,
                    Some("New List".into()),
                    true,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| this.new_list(window, cx))),
            )
            .child(
                tool("cm-rename", icons::EDIT, None, has_list, false)
                    .on_click(cx.listener(|this, _, window, cx| this.rename_list(window, cx))),
            )
            .child(
                tool("cm-delete-list", icons::TRASH, None, has_list, false)
                    .on_click(cx.listener(|this, _, window, cx| this.delete_list(window, cx))),
            )
            .child(div().w(px(8.)))
            .child(
                tool(
                    "cm-new-cheat",
                    icons::ADD,
                    Some("New Cheat".into()),
                    true,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| this.add_cheat(window, cx))),
            )
            .child(
                tool(
                    "cm-paste",
                    icons::CLIPPY,
                    Some("Paste".into()),
                    true,
                    self.paste_open,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.paste_open = !this.paste_open;
                    cx.notify();
                })),
            )
            .child(div().w(px(8.)))
            .child(
                tool(
                    "cm-compile",
                    icons::SYMBOL_EVENT,
                    Some(if busy == Busy::Compile {
                        "Compiling…".into()
                    } else {
                        "Compile".into()
                    }),
                    has_list && idle,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| this.run(Busy::Compile, window, cx))),
            )
            .child(
                tool(
                    "cm-send",
                    icons::PLAY,
                    Some(if busy == Busy::Send {
                        "Sending…".into()
                    } else if once {
                        "Send Once".into()
                    } else {
                        "Send to Engine".into()
                    }),
                    has_list && idle && connected,
                    true,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if connected {
                        this.run(Busy::Send, window, cx)
                    }
                })),
            )
            .child(mode)
            .child(
                tool(
                    "cm-conflicts",
                    icons::WARNING,
                    Some(if busy == Busy::Check {
                        "Checking…".into()
                    } else {
                        "Check Conflicts".into()
                    }),
                    has_list && idle,
                    false,
                )
                .tooltip(|window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(
                        "Which ticked cheats write the same memory",
                    )
                    .build(window, cx)
                })
                .on_click(cx.listener(|this, _, _, cx| this.check_conflicts(cx))),
            )
            .child(
                tool(
                    "cm-save",
                    icons::SAVE,
                    Some("Save .bin".into()),
                    has_list && idle,
                    false,
                )
                .on_click(cx.listener(|this, _, window, cx| this.run(Busy::Save, window, cx))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .px(px(8.))
                    .h(px(22.))
                    .rounded_full()
                    .border_1()
                    .border_color(if self.engine_on {
                        rgb(0x3c8a3c)
                    } else {
                        theme::widget_border()
                    })
                    .text_size(px(11.5))
                    .text_color(if self.engine_on {
                        rgb(0x89d185)
                    } else {
                        theme::description_foreground()
                    })
                    .child(div().size(px(7.)).rounded_full().bg(if self.engine_on {
                        rgb(0x89d185)
                    } else {
                        rgb(0x6e6e6e)
                    }))
                    .child(if self.engine_on {
                        "Engine on"
                    } else {
                        "Engine off"
                    }),
            )
            .when(!connected, |d| {
                d.child(
                    div()
                        .text_color(theme::description_foreground())
                        .child("No emulator"),
                )
            });

        // ── The list ──
        let query = self.filter.read(cx).value().to_lowercase();
        let mut rows = div()
            .id("cm-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        if lists_empty(cx) {
            rows = rows.child(
                div()
                    .p(px(10.))
                    .text_color(theme::description_foreground())
                    .line_height(relative(1.5))
                    .child(
                        "This game has no cheat lists yet. Make one with New List, or paste codes.",
                    ),
            );
        } else if cheats_list.is_empty() {
            rows = rows.child(
                div()
                    .p(px(10.))
                    .text_color(theme::description_foreground())
                    .child("This list is empty: add cheats with New Cheat or Paste."),
            );
        }
        for (index, c) in cheats_list.iter().enumerate() {
            if !query.is_empty()
                && !c.name.to_lowercase().contains(&query)
                && !c
                    .section
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&query)
                && !c.source.to_lowercase().contains(&query)
            {
                continue;
            }
            let dot =
                cheats::compiled(cx, &c.source).map(|r| if r.errors { 0xf14c4c } else { 0x89d185 });
            let selected = index == self.selected;
            let on = c.enabled;
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("cm-row-{index}")))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .h(px(24.))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(theme::list_active_selection()))
                    .when(!selected, |d| d.hover(|s| s.bg(theme::toolbar_hover())))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.select(index, window, cx)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("cm-tick-{index}")))
                            .child(tick(on, false))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.update_list(cx, |list| {
                                    if let Some(c) = list.cheats.get_mut(index) {
                                        c.enabled = !c.enabled;
                                    }
                                });
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(!on, |d| d.text_color(theme::description_foreground()))
                            .child(match &c.section {
                                Some(s) => format!(
                                    "{s} › {}",
                                    if c.name.is_empty() {
                                        "Untitled"
                                    } else {
                                        &c.name
                                    }
                                ),
                                None => {
                                    if c.name.is_empty() {
                                        "Untitled".into()
                                    } else {
                                        c.name.clone()
                                    }
                                }
                            }),
                    )
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .text_size(px(11.))
                            .child(
                                c.source
                                    .lines()
                                    .filter(|l| !l.trim().is_empty())
                                    .count()
                                    .to_string(),
                            ),
                    )
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .when_some(dot, |d, color| d.bg(rgb(color))),
                    ),
            );
        }
        let all = !cheats_list.is_empty() && enabled == cheats_list.len();
        let list_pane = div()
            .w(px(280.))
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme::widget_border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(6.))
                    .child(
                        div()
                            .id("cm-tick-all")
                            .child(tick(all, enabled > 0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_list(cx, |list| {
                                    for c in &mut list.cheats {
                                        c.enabled = !all;
                                    }
                                })
                            })),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(12.))
                            .text_color(theme::description_foreground())
                            .child(format!("{enabled} / {} on", cheats_list.len())),
                    )
                    .child(div().flex_1().child(Input::new(&self.filter).xsmall())),
            )
            .child(rows);

        // ── The selected cheat ──
        let cheat = cheats_list.get(self.selected).cloned();
        let editor = match cheat {
            None => div()
                .flex_1()
                .p(px(16.))
                .text_color(theme::description_foreground())
                .child("Select a cheat to edit it.")
                .into_any_element(),
            Some(c) => {
                let result = cheats::compiled(cx, &c.source);
                let codes = result.as_ref().map(|r| r.codes_text()).unwrap_or_default();
                let copy = codes.clone();
                let on = c.enabled;
                div()
                    .id("cm-editor")
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .p(px(12.))
                    .overflow_y_scroll()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().flex_1().child(Input::new(&self.name)))
                            .child(div().w(px(160.)).child(Input::new(&self.section)))
                            .child(
                                div()
                                    .id("cm-on")
                                    .flex()
                                    .items_center()
                                    .gap(px(5.))
                                    .cursor_pointer()
                                    .child(tick(on, false))
                                    .child("On")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let index = this.selected;
                                        this.update_list(cx, |list| {
                                            if let Some(c) = list.cheats.get_mut(index) {
                                                c.enabled = !c.enabled;
                                            }
                                        });
                                    })),
                            )
                            .child(
                                tool("cm-ask", icons::SPARKLE, Some("Ask Claude".into()), true, false)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let Some(entry) = Self::entry(cx) else { return };
                                        let Some(c) = entry.list.cheats.get(this.selected).cloned() else {
                                            return;
                                        };
                                        super::ai_studio::ask_claude(
                                            format!(
                                                "Explain the cheat \"{}\" from my list \"{}\": what each line does, which addresses it touches and what they are (label_at, code_listing). If it looks broken or could be done better, say so and suggest a fix (cheat_compile to check it).\n\n```\n{}\n```",
                                                c.name, entry.list.title, c.source.trim()
                                            ),
                                            window,
                                            cx,
                                        );
                                    })),
                            )
                            .child(tool("cm-remove", icons::TRASH, None, true, false).on_click(
                                cx.listener(|this, _, window, cx| this.remove_cheat(window, cx)),
                            )),
                    )
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(13.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(theme::input_border())
                            .bg(theme::input_bg())
                            .child(Textarea::new(&self.source).appearance(false)),
                    )
                    .child(Input::new(&self.notes))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .p(px(8.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(theme::widget_border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .child("Compiled"),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_color(theme::description_foreground())
                                            .child(match &result {
                                                Some(r) => cheats::plural(r.codes.len(), "code"),
                                                None if c.source.trim().is_empty() => {
                                                    "no source".into()
                                                }
                                                None => "compiling…".into(),
                                            }),
                                    )
                                    .child(
                                        tool(
                                            "cm-copy",
                                            icons::COPY,
                                            Some("Copy".into()),
                                            !codes.is_empty(),
                                            false,
                                        )
                                        .on_click(
                                            move |_, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    copy.clone(),
                                                ))
                                            },
                                        ),
                                    ),
                            )
                            .when_some(result.filter(|r| r.errors), |d, r| {
                                d.children(r.diagnostics.into_iter().filter(|d| d.error).map(|x| {
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgb(0xf48771))
                                        .child(format!("line {}: {}", x.line, x.message))
                                }))
                            })
                            .child(
                                div()
                                    .font_family(theme::MONO_FONT)
                                    .text_size(px(12.5))
                                    .children(
                                        codes
                                            .lines()
                                            .map(|l| div().child(l.to_owned()))
                                            .collect::<Vec<_>>(),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
        };

        div()
            .id("cheat-manager")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::editor_bg())
            .child(toolbar)
            .when(self.paste_open, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .px(px(10.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(theme::widget_border())
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(12.5))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(theme::input_border())
                                .bg(theme::input_bg())
                                .child(Textarea::new(&self.paste).appearance(false)),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(12.))
                                        .text_color(theme::description_foreground())
                                        .child("One cheat per #Name, [Name] or name line above its codes."),
                                )
                                .child(tool("cm-paste-cancel", icons::CLOSE, Some("Cancel".into()), true, false)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.paste_open = false;
                                        cx.notify();
                                    })))
                                .child(tool("cm-paste-add", icons::ADD, Some("Add".into()), true, true)
                                    .on_click(cx.listener(|this, _, window, cx| this.paste(window, cx)))),
                        ),
                )
            })
            .when_some(self.message.clone(), |d, (text, error)| {
                d.child(
                    div()
                        .px(px(10.))
                        .py(px(5.))
                        .text_size(px(12.))
                        .border_b_1()
                        .border_color(theme::widget_border())
                        .text_color(if error { rgb(0xf48771) } else { theme::description_foreground() })
                        .child(text),
                )
            })
            .child(div().flex().flex_1().min_h_0().child(list_pane).child(editor))
    }
}

fn lists_empty(cx: &App) -> bool {
    cheats::lists(cx).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fields_follow_their_cheat_not_its_place() {
        let cheat = |name: &str| Cheat {
            name: name.into(),
            ..Default::default()
        };
        let loaded = Loaded {
            file: "Cheats".into(),
            index: 1,
            cheat: Some(cheat("Ammo")),
        };
        let mut list = vec![cheat("Health"), cheat("Ammo"), cheat("Speed")];
        list[1].enabled = true;
        assert_eq!(loaded.place(&list), Some(1));
        list.remove(0);
        assert_eq!(loaded.place(&list), Some(0));
        // Gone: "Speed" is at its place now, and must not take what is typed.
        list.insert(0, cheat("Health"));
        list.remove(1);
        assert_eq!(loaded.place(&list), None);
        let none = Loaded {
            index: 0,
            cheat: None,
            ..loaded
        };
        assert_eq!((none.place(&[]), none.place(&list)), (Some(0), None));
    }
}
