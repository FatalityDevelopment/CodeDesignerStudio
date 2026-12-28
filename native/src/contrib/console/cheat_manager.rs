//! The Cheat Manager (`web/src/contrib/console/cheatManager.tsx`), as Code Designer's Cheat List window: the game's
//! cheat lists; each cheat ticked on or off, with its name, section, source (raw codes and Code Designer Script,
//! compiled as you type) and notes; Compile, Send (once, as memory writes, or to the emulator's cheat engine, where
//! the ticked cheats hold every frame) and Save .bin. Check Conflicts says which ticked cheats write the same memory.
//! The list is shown in its file's order, a heading over each section's cheats (`cheat_groups`); a cheat or a whole
//! group is dragged elsewhere. What the engine holds is asked for now and then, so each cheat shows whether it is on in
//! the game, not only ticked here.

use std::{cell::Cell, ops::Range, rc::Rc, time::Duration};

use gpui_kit::{
    App, AppContext, ClipboardItem, Context, DragMoveEvent, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, PromptLevel, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
    component::Sizable,
    component::input::{Input, InputEvent, InputState, Textarea, TextareaState},
    component::menu::{DropdownMenu, PopupMenuItem},
    component::tooltip::Tooltip,
    div,
    prelude::FluentBuilder,
    px, relative, rgb,
};

use super::{
    cheat_groups::{self, Group, Ticks},
    cheats::{self, Cheat, CheatList, Code},
    conflicts, target,
};
use crate::{
    base::{
        icons::{self, icon},
        storage,
    },
    platform::{dialogs, notifications},
    theme,
    workbench::{
        page::{self, muted, tool},
        parts, quick_input,
    },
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
    /// The codes the engine applies for the list, None when it applies none.
    engine: Option<Vec<Code>>,
    /// What the list as it is now would send; None while that is not known or does not compile.
    ticked: Option<Vec<Code>>,
    /// The list both were asked for.
    seen: Option<cheats::ListFile>,
    asking: Option<Task<()>>,
    _poll: Task<()>,
    /// The sections folded in the list `folded_in` ("" for the cheats without one).
    folded: Vec<String>,
    folded_in: String,
    over: Option<Over>,
    width: Rc<Cell<f32>>,
    message: Option<(String, bool)>,
    compiling: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// Whether the engine applies the list.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Engine {
    Off,
    /// The ticked cheats, as they are now.
    On,
    /// What was sent, and the list changed since.
    Changed,
    /// Something under the list's name, sent by another program or before Studio started: which codes is not known.
    Unknown,
}

fn engine_state(engine: Option<&[Code]>, ticked: Option<&[Code]>) -> Engine {
    match (engine, ticked) {
        (None, _) => Engine::Off,
        (Some([]), _) => Engine::Unknown,
        (Some(held), Some(now)) if held == now => Engine::On,
        _ => Engine::Changed,
    }
}

/// A cheat in the game, beside its tick.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mark {
    None,
    /// Ticked, and the engine applies it.
    Held,
    /// Ticked, but the engine does not apply it, or not as it is now.
    Waiting,
    /// No longer ticked, but the engine applies it until the list is sent.
    Stale,
}

fn mark(enabled: bool, engine: Option<&[Code]>, codes: Option<&[Code]>) -> Mark {
    let held = engine
        .zip(codes)
        .is_some_and(|(held, codes)| cheats::holds(held, codes));
    match (enabled, held) {
        (true, true) => Mark::Held,
        (true, false) => Mark::Waiting,
        (false, true) => Mark::Stale,
        (false, false) => Mark::None,
    }
}

const GREEN: u32 = 0x89d185;
const AMBER: u32 = 0xe8a030;

/// What is dragged in the list: a cheat, or a whole group.
#[derive(Clone)]
struct Dragged {
    file: String,
    cheats: Range<usize>,
    group: bool,
    title: SharedString,
}

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(3.))
            .rounded(px(4.))
            .bg(theme::list_active_selection())
            .opacity(0.9)
            .font_family(theme::UI_FONT)
            .text_size(px(13.))
            .text_color(theme::foreground())
            .child(self.title.clone())
    }
}

/// Where the pointer is while something is dragged over the list.
#[derive(Clone, Copy, PartialEq)]
enum Over {
    /// The upper or lower half of a cheat's row.
    Cheat { index: usize, below: bool },
    /// The heading of the group that starts at this cheat.
    Group(usize),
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
        // The engine's cheats change without this page: another chat or pane sends some, the emulator restarts.
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if this.update(cx, |this, cx| this.ask_engine(cx)).is_err() {
                    break;
                }
            }
        });
        Self {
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
            engine: None,
            ticked: None,
            seen: None,
            asking: None,
            _poll: poll,
            folded: Vec::new(),
            folded_in: String::new(),
            over: None,
            width: Rc::new(Cell::new(f32::MAX)),
            message: None,
            compiling: None,
            _subscriptions: subscriptions,
        }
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

    /// Asks what the engine holds a moment after the list changed, whoever changed it.
    fn follow_list(&mut self, entry: &Option<cheats::ListFile>, cx: &mut Context<Self>) {
        if self.seen == *entry {
            return;
        }
        if self.seen.as_ref().map(|e| &e.file) != entry.as_ref().map(|e| &e.file) {
            self.engine = None;
        }
        self.seen = entry.clone();
        self.asking = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.ticked = None;
                this.ask_engine(cx);
            });
        }));
    }

    fn ask_engine(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.seen.clone() else {
            return;
        };
        let weak = cx.entity().downgrade();
        cheats::engine_codes(cx, cheats::engine_name(&entry.list), move |codes, cx| {
            let _ = weak.update(cx, |this, cx| {
                if this.seen.as_ref() != Some(&entry) {
                    return;
                }
                if this.engine != codes {
                    this.engine = codes;
                    cx.notify();
                }
                // What the list says now only matters beside what the engine holds.
                if this.engine.is_none() || this.ticked.is_some() {
                    return;
                }
                let weak = cx.entity().downgrade();
                cheats::list_codes(cx, entry.list.clone(), move |codes, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let codes = codes.ok().map(|cheats| cheats.concat());
                        if this.seen.as_ref() == Some(&entry) && this.ticked != codes {
                            this.ticked = codes;
                            cx.notify();
                        }
                    });
                });
            });
        });
    }

    /// Takes the list's cheats out of the engine; they stay ticked.
    fn stop_applying(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = Self::entry(cx) else { return };
        let weak = cx.entity().downgrade();
        cheats::send_to_engine(
            cx,
            cheats::engine_name(&entry.list),
            Vec::new(),
            move |result, cx| {
                let _ = weak.update(cx, |this, cx| {
                    match result {
                        Ok(_) => this.say("The engine no longer applies this list.", false, cx),
                        Err(e) => this.say(e, true, cx),
                    }
                    this.ask_engine(cx);
                });
            },
        );
    }

    fn is_folded(&self, section: &Option<String>) -> bool {
        let section = section.as_deref().unwrap_or("");
        self.folded.iter().any(|s| s == section)
    }

    fn fold(&mut self, section: &Option<String>, fold: bool, cx: &mut Context<Self>) {
        let section = section.clone().unwrap_or_default();
        self.folded.retain(|s| *s != section);
        if fold {
            self.folded.push(section);
        }
        storage::set(&self.folded_in, self.folded.clone());
        cx.notify();
    }

    /// The folded sections kept for the list shown.
    fn read_folded(&mut self, file: &str, cx: &App) {
        let key = format!("cheatManager.folded.{}/{file}", cheats::loaded_game(cx));
        if self.folded_in != key {
            self.folded = storage::get(&key)
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default();
            self.folded_in = key;
        }
    }

    /// Reorders the list; `place` says where the cheat at a place is afterwards. The fields keep their cheat.
    fn reorder(
        &mut self,
        change: impl FnOnce(&mut Vec<Cheat>),
        place: impl Fn(usize) -> usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = |cx: &App, i: usize| Self::entry(cx).and_then(|e| e.list.cheats.get(i).cloned());
        let before = at(cx, self.selected);
        self.update_list(cx, |list| change(&mut list.cheats));
        self.selected = place(self.selected);
        if at(cx, self.selected) == before
            && let Some(loaded) = &mut self.loaded
        {
            loaded.index = self.selected;
        } else {
            // It went to another section, which its field shows.
            self.loaded = None;
        }
        self.load_selected(window, cx);
        cx.notify();
    }

    fn drop_on(
        &mut self,
        dragged: &Dragged,
        over: Over,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(entry) = Self::entry(cx)
            .filter(|e| e.file == dragged.file && dragged.cheats.end <= e.list.cheats.len())
        else {
            return;
        };
        let index = match over {
            Over::Cheat { index, .. } | Over::Group(index) => index,
        };
        let from = dragged.cheats.clone();
        let groups = cheat_groups::groups(&entry.list.cheats);
        let Some(target) = groups.iter().find(|g| g.cheats.contains(&index)) else {
            return;
        };
        // A group takes the place of the one it is dropped on; a cheat goes to the half of the row it is over.
        let to = if dragged.group {
            if target.cheats.start > from.start {
                target.cheats.end
            } else {
                target.cheats.start
            }
        } else {
            index + usize::from(matches!(over, Over::Cheat { below: true, .. }))
        };
        let section = target.section.clone();
        let group = dragged.group;
        let moved = from.clone();
        self.reorder(
            move |cheats| {
                if group {
                    cheat_groups::move_group(cheats, &from, to);
                } else {
                    cheat_groups::move_cheat(cheats, from.start, to, section);
                }
            },
            |i| cheat_groups::place_after_move(i, &moved, to),
            window,
            cx,
        );
    }

    /// Puts the cheats of each section together.
    fn gather(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = Self::entry(cx) else { return };
        let order = cheat_groups::gathered(&entry.list.cheats);
        let places = order.clone();
        self.reorder(
            move |cheats| *cheats = order.iter().map(|i| cheats[*i].clone()).collect(),
            |i| places.iter().position(|p| *p == i).unwrap_or(i),
            window,
            cx,
        );
    }

    /// A new cheat at the end of a group.
    fn add_to_group(&mut self, group: &Group, window: &mut Window, cx: &mut Context<Self>) {
        let (at, section) = (group.cheats.end, group.section.clone());
        self.fold(&section, false, cx);
        self.update_list(cx, |list| {
            let cheat = Cheat {
                name: "New cheat".into(),
                enabled: true,
                section,
                ..Default::default()
            };
            list.cheats.insert(at.min(list.cheats.len()), cheat);
        });
        self.loaded = None;
        self.select(at, window, cx);
        self.name.update(cx, |s, cx| s.focus(window, cx));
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
        self.fold(&None, false, cx);
        self.loaded = None;
        self.select(last, window, cx);
        self.name.update(cx, |s, cx| s.focus(window, cx));
    }

    fn remove_cheat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let index = self.selected;
        let Some(mut entry) = Self::entry(cx) else {
            return;
        };
        let Some(removed) = cheat_groups::remove(&mut entry.list.cheats, index) else {
            return;
        };
        let file = entry.file;
        cheats::put_list(cx, &file, entry.list);
        self.loaded = None;
        let count = Self::entry(cx).map(|e| e.list.cheats.len()).unwrap_or(0);
        self.select(index.min(count.saturating_sub(1)), window, cx);
        let name = title(&removed.cheat);
        let text = format!("Deleted the cheat \"{name}\".");
        let game = cheats::loaded_game(cx);
        let weak = cx.entity().downgrade();
        notifications::with_action(cx, text, "Undo", move |window, cx| {
            let Some(at) = cheats::restore_cheat(cx, &game, &file, removed.clone()) else {
                notifications::error(
                    cx,
                    format!("\"{name}\" could not be put back: its list is not open."),
                    target::OUTPUT_CHANNEL,
                );
                return;
            };
            let _ = weak.update(cx, |this, cx| {
                if Self::entry(cx).is_some_and(|e| e.file == file) {
                    this.fold(&removed.cheat.section, false, cx);
                    this.loaded = None;
                    this.select(at, window, cx);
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
                        this.ask_engine(cx);
                    });
                }
            };
            match what {
                Busy::Compile => finish(
                    Ok(format!(
                        "{} on: {}.",
                        cheats::plural(enabled, "cheat"),
                        cheats::plural(codes.iter().map(Vec::len).sum(), "code")
                    )),
                    cx,
                ),
                Busy::Send if once => cheats::send_once(cx, codes.concat(), finish),
                Busy::Send => cheats::send_to_engine(cx, cheats::engine_name(&list), codes, finish),
                Busy::Save => {
                    let codes = codes.concat();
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

fn title(c: &Cheat) -> String {
    if c.name.is_empty() {
        "Untitled".into()
    } else {
        c.name.clone()
    }
}

fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    move |window, cx| Tooltip::new(text).build(window, cx)
}

/// Below this width the toolbar's less needed words go, so it stays one row.
const NARROW: f32 = 800.;

impl CheatManager {
    fn toolbar(
        &self,
        entry: Option<&cheats::ListFile>,
        connected: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let narrow = self.width.get() < NARROW;
        let (busy, once) = (self.busy, self.once);
        let has_list = entry.is_some();
        let ready = has_list && busy == Busy::None;
        let state = engine_state(self.engine.as_deref(), self.ticked.as_deref());
        let word = |text: &str| (!narrow).then(|| text.to_owned());

        let lists: Vec<cheats::ListFile> = cheats::lists(cx).to_vec();
        let active = entry.map(|e| e.file.clone()).unwrap_or_default();
        let label: SharedString = entry
            .map(|e| e.list.title.clone().into())
            .unwrap_or_else(|| "No cheat lists".into());
        let weak = cx.entity().downgrade();
        let picker = page::picker("cm-list", label)
            .max_w(px(if narrow { 130. } else { 200. }))
            .dropdown_menu(move |mut menu, _, _| {
                for l in &lists {
                    let file = l.file.clone();
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{} ({})", l.list.title, l.list.cheats.len()))
                            .checked(l.file == active)
                            .on_click(move |_, window, cx| {
                                cheats::set_active(cx, &file);
                                let _ = weak.update(cx, |this, cx| this.select(0, window, cx));
                            }),
                    );
                }
                let item =
                    |name: &'static str, run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                        let weak = weak.clone();
                        PopupMenuItem::new(name).on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| run(this, window, cx));
                        })
                    };
                if !lists.is_empty() {
                    menu = menu.separator();
                }
                menu.item(item("New List…", Self::new_list))
                    .item(item("Rename List…", Self::rename_list).disabled(!has_list))
                    .item(item("Delete List…", Self::delete_list).disabled(!has_list))
            });

        let weak = cx.entity().downgrade();
        let mode = page::picker("cm-mode", if once { "Once" } else { "Every frame" })
            .dropdown_menu(move |mut menu, _, _| {
                for (value, title) in [
                    (false, "Every frame (the cheat engine)"),
                    (true, "Once (a memory write)"),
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

        let apart = entry.is_some_and(|e| {
            cheat_groups::gathered(&e.list.cheats)
                .windows(2)
                .any(|w| w[0] > w[1])
        });
        let applies = self.engine.is_some();
        let weak = cx.entity().downgrade();
        let more = page::more("cm-more").dropdown_menu(move |menu, _, _| {
            let item =
                |name: &'static str,
                 enabled: bool,
                 run: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                    let weak = weak.clone();
                    PopupMenuItem::new(name)
                        .disabled(!enabled)
                        .on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| run(this, window, cx));
                        })
                };
            menu.item(item("Compile the Ticked Cheats", ready, |this, w, cx| {
                this.run(Busy::Compile, w, cx)
            }))
            .item(item("Check Conflicts", ready, |this, _, cx| {
                this.check_conflicts(cx)
            }))
            .item(item("Save as .bin…", ready, |this, w, cx| {
                this.run(Busy::Save, w, cx)
            }))
            .separator()
            .item(item("Put Each Section Together", apart, Self::gather))
            .separator()
            .item(item("Stop Applying This List", applies, |this, _, cx| {
                this.stop_applying(cx)
            }))
        });

        let (colour, words, about) = match state {
            _ if !connected => (
                None,
                "No emulator",
                "Start an emulator to send cheats to its game.",
            ),
            Engine::Off => (
                None,
                "Not applied",
                "The cheat engine holds nothing of this list: send it.",
            ),
            Engine::On => (
                Some(GREEN),
                "Applied",
                "The cheat engine holds the ticked cheats, as they are now.",
            ),
            Engine::Unknown => (
                None,
                "Applied before",
                "The cheat engine holds codes of this list, but not sent from here: send it to be sure they are these.",
            ),
            Engine::Changed => (
                Some(AMBER),
                "Changed since sent",
                "The cheat engine still holds what was sent before: send the list again.",
            ),
        };
        let pill = div()
            .id("cm-engine")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(4.))
            .text_color(colour.map(rgb).unwrap_or(theme::description_foreground()))
            .child(dot(colour, colour.is_some()))
            .child(words)
            .tooltip(tip(about));

        page::toolbar()
            .flex_nowrap()
            .overflow_hidden()
            .child(picker)
            .child(page::separator())
            .child(
                tool("cm-new-cheat", icons::ADD, word("New Cheat"), true, false)
                    .flex_none()
                    .tooltip(tip("New Cheat"))
                    .on_click(cx.listener(|this, _, window, cx| this.add_cheat(window, cx))),
            )
            .child(
                tool(
                    "cm-paste",
                    icons::CLIPPY,
                    word("Paste"),
                    true,
                    self.paste_open,
                )
                .flex_none()
                .tooltip(tip(
                    "Add cheats from text: names, each with its codes under it",
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.paste_open = !this.paste_open;
                    cx.notify();
                })),
            )
            .child(div().flex_1())
            .child(pill)
            .child(page::separator())
            .child(
                tool(
                    "cm-send",
                    icons::PLAY,
                    Some(match busy {
                        Busy::Send => "Sending…".into(),
                        Busy::Compile => "Compiling…".into(),
                        Busy::Check => "Checking…".into(),
                        _ => "Send".into(),
                    }),
                    ready && connected,
                    // Quiet once there is nothing new to send.
                    once || state != Engine::On,
                )
                .flex_none()
                .tooltip(tip(if once {
                    "Write the ticked cheats' codes to memory once"
                } else {
                    "Have the cheat engine apply the ticked cheats, every frame"
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if connected {
                        this.run(Busy::Send, window, cx)
                    }
                })),
            )
            .child(mode)
            .child(more)
    }

    fn list_pane(
        &mut self,
        entry: Option<&cheats::ListFile>,
        connected: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let cheats_list: &[Cheat] = entry.map(|e| e.list.cheats.as_slice()).unwrap_or_default();
        let file = entry.map(|e| e.file.clone()).unwrap_or_default();
        self.read_folded(&file, cx);
        let query = self.filter.read(cx).value().to_lowercase();
        let found = |c: &Cheat| {
            query.is_empty()
                || c.name.to_lowercase().contains(&query)
                || c.source.to_lowercase().contains(&query)
                || c.section
                    .as_ref()
                    .is_some_and(|s| s.to_lowercase().contains(&query))
        };
        // Where a drag would drop, while there is one.
        let over = self.over.filter(|_| cx.has_active_drag());
        let mut rows = div()
            .id("cm-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .pb(px(12.))
            .overflow_y_scroll()
            .on_drop(cx.listener(|this, dragged: &Dragged, window, cx| {
                if let Some(over) = this.over.take() {
                    this.drop_on(dragged, over, window, cx);
                }
            }));
        let hint = |text: &'static str| muted(text).p(px(10.)).line_height(relative(1.5));
        if entry.is_none() {
            rows = rows.child(hint(
                "This game has no cheat lists yet. Add a cheat with New Cheat, or paste codes.",
            ));
        } else if cheats_list.is_empty() {
            rows = rows.child(hint(
                "This list is empty: add cheats with New Cheat or Paste.",
            ));
        } else if !cheats_list.iter().any(&found) {
            rows = rows.child(hint("No cheat has that in its name, section or codes."));
        }
        let groups = cheat_groups::groups(cheats_list);
        // A list without sections needs no headings.
        let headings = groups.len() > 1 || groups.iter().any(|g| g.section.is_some());
        for g in &groups {
            let shown: Vec<usize> = g
                .cheats
                .clone()
                .filter(|i| found(&cheats_list[*i]))
                .collect();
            if shown.is_empty() {
                continue;
            }
            // What the filter found is never hidden in a fold.
            let folded = headings && query.is_empty() && self.is_folded(&g.section);
            if headings {
                rows = rows.child(self.heading(
                    &file,
                    g,
                    &cheats_list[g.cheats.clone()],
                    folded,
                    over,
                    cx,
                ));
            }
            if folded {
                continue;
            }
            for index in shown {
                rows = rows.child(self.row(
                    &file,
                    index,
                    &cheats_list[index],
                    connected,
                    headings,
                    over,
                    cx,
                ));
            }
        }

        let all = cheat_groups::ticks(cheats_list);
        let on = cheats_list.iter().filter(|c| c.enabled).count();
        div()
            .w(px(290.))
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme::widget_border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(6.))
                    .child(
                        div()
                            .id("cm-tick-all")
                            .cursor_pointer()
                            .child(page::check(all == Ticks::All, all == Ticks::Some))
                            .tooltip(tip("Tick every cheat, or none"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.update_list(cx, |list| {
                                    cheat_groups::toggle_all(&mut list.cheats)
                                })
                            })),
                    )
                    .child(muted(format!("{on} of {} on", cheats_list.len())).flex_none())
                    .child(div().flex_1().child(Input::new(&self.filter).xsmall())),
            )
            .child(rows)
    }

    /// A section's heading: folds it, ticks all of it, drags all of it.
    fn heading(
        &self,
        file: &str,
        group: &Group,
        cheats: &[Cheat],
        folded: bool,
        over: Option<Over>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let start = group.cheats.start;
        let range = group.cheats.clone();
        let state = cheat_groups::ticks(cheats);
        let on = cheats.iter().filter(|c| c.enabled).count();
        let name: SharedString = group
            .section
            .clone()
            .unwrap_or_else(|| "No section".into())
            .into();
        let hovered: SharedString = format!("cm-group-{start}").into();
        let (section, adding) = (group.section.clone(), group.clone());
        self.draggable(
            div().id(hovered.clone()),
            Dragged {
                file: file.to_owned(),
                cheats: range.clone(),
                group: true,
                title: format!("{name} ({})", cheats.len()).into(),
            },
            move |_| Over::Group(start),
            cx,
        )
        .group(hovered.clone())
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .h(px(26.))
        .mt(px(2.))
        .pl(px(6.))
        .pr(px(10.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::list_hover()))
        .when(over == Some(Over::Group(start)), |d| {
            d.bg(theme::editor_group_drop_bg())
        })
        .on_click(cx.listener(move |this, _, _, cx| this.fold(&section, !folded, cx)))
        .child(icon(
            if folded {
                icons::CHEVRON_RIGHT
            } else {
                icons::CHEVRON_DOWN
            },
            px(14.),
        ))
        .child(
            div()
                .id(SharedString::from(format!("cm-group-tick-{start}")))
                .child(page::check(state == Ticks::All, state == Ticks::Some))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.update_list(cx, |list| {
                        if let Some(cheats) = list.cheats.get_mut(range.clone()) {
                            cheat_groups::toggle_all(cheats);
                        }
                    });
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .when(group.section.is_none(), |d| {
                    d.text_color(theme::description_foreground())
                })
                .child(name),
        )
        .child(
            parts::action_button(format!("cm-group-add-{start}"), icons::ADD)
                .invisible()
                .group_hover(hovered, |s| s.visible())
                .tooltip(tip("New cheat in this section"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.add_to_group(&adding, window, cx)
                })),
        )
        .child(muted(format!("{on}/{}", cheats.len())).text_size(px(12.)))
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        file: &str,
        index: usize,
        c: &Cheat,
        connected: bool,
        indented: bool,
        over: Option<Over>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let compiled = cheats::compiled(cx, &c.source);
        let wrong = compiled.as_ref().is_some_and(|r| r.errors);
        let codes = compiled.map(|r| r.code_list());
        let selected = index == self.selected;
        let on = c.enabled;
        let mark = if connected {
            mark(on, self.engine.as_deref(), codes.as_deref())
        } else {
            Mark::None
        };
        let line = match over {
            Some(Over::Cheat { index: i, below }) if i == index => Some(below),
            _ => None,
        };
        self.draggable(
            div().id(SharedString::from(format!("cm-row-{index}"))),
            Dragged {
                file: file.to_owned(),
                cheats: index..index + 1,
                group: false,
                title: title(c).into(),
            },
            move |below| Over::Cheat { index, below },
            cx,
        )
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .pl(px(if indented { 26. } else { 10. }))
        .pr(px(10.))
        .h(px(24.))
        .cursor_pointer()
        .when(selected, |d| d.bg(theme::list_active_selection()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::toolbar_hover())))
        .on_click(cx.listener(move |this, _, window, cx| this.select(index, window, cx)))
        .child(
            div()
                .id(SharedString::from(format!("cm-tick-{index}")))
                .child(page::check(on, false))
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
                .child(title(c)),
        )
        .when(wrong, |d| {
            d.child(
                div()
                    .id(SharedString::from(format!("cm-wrong-{index}")))
                    .child(icon(icons::ERROR, px(14.)).text_color(rgb(0xf14c4c)))
                    .tooltip(tip("Its codes do not compile")),
            )
        })
        .when_some(
            match mark {
                Mark::None => None,
                Mark::Held => Some((GREEN, true, "The cheat engine applies it")),
                Mark::Waiting => Some((
                    if self.engine.as_ref().is_some_and(|e| !e.is_empty()) {
                        AMBER
                    } else {
                        0x8b8b8b
                    },
                    false,
                    if self.engine.as_ref().is_some_and(|e| e.is_empty()) {
                        "Ticked; whether the cheat engine applies it is not known: send the list"
                    } else {
                        "Ticked, but the cheat engine does not apply it yet: send the list"
                    },
                )),
                Mark::Stale => Some((
                    AMBER,
                    true,
                    "No longer ticked, but the cheat engine applies it until the list is sent",
                )),
            },
            |d, (colour, filled, about)| {
                d.child(
                    div()
                        .id(SharedString::from(format!("cm-mark-{index}")))
                        .p(px(2.))
                        .child(dot(Some(colour), filled))
                        .tooltip(tip(about)),
                )
            },
        )
        .when_some(line, |d, below| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .h(px(2.))
                    .bg(theme::focus_border())
                    .when(below, |d| d.bottom_0())
                    .when(!below, |d| d.top_0()),
            )
        })
    }

    /// Makes a row something to drag, and to drag over: `over` says where the pointer is, given whether it is in the
    /// row's lower half.
    fn draggable(
        &self,
        row: gpui_kit::Stateful<gpui_kit::Div>,
        dragged: Dragged,
        over: impl Fn(bool) -> Over + 'static,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let weak = cx.entity().downgrade();
        row.on_drag(dragged, move |dragged, _, _, cx| {
            let _ = weak.update(cx, |this, _| this.over = None);
            cx.new(|_| dragged.clone())
        })
        .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<Dragged>, _, cx| {
            if !e.bounds.contains(&e.event.position) {
                return;
            }
            let over = Some(over(e.event.position.y > e.bounds.center().y));
            if this.over != over {
                this.over = over;
                cx.notify();
            }
        }))
    }
}

/// A round mark: filled, or a ring.
fn dot(colour: Option<u32>, filled: bool) -> gpui_kit::Div {
    let colour = rgb(colour.unwrap_or(0x6e6e6e));
    div()
        .size(px(8.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(colour)
        .when(filled, |d| d.bg(colour))
}

impl Render for CheatManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cheats::ensure_loaded(cx);
        let entry = Self::entry(cx);
        self.follow_list(&entry, cx);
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
        let toolbar = self.toolbar(entry.as_ref(), connected, cx);
        let list_pane = self.list_pane(entry.as_ref(), connected, cx);
        let cheats_list: &[Cheat] = entry
            .as_ref()
            .map(|e| e.list.cheats.as_slice())
            .unwrap_or_default();

        // ── The selected cheat ──
        let cheat = cheats_list.get(self.selected).cloned();
        let editor = match cheat {
            None => div()
                .flex_1()
                .p(px(16.))
                .child(muted("Select a cheat to edit it."))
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
                                    .child(page::check(on, false))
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
                                        page::section_title("Compiled"),
                                    )
                                    .child(
                                        muted(match &result {
                                                Some(r) => cheats::plural(r.codes.len(), "code"),
                                                None if c.source.trim().is_empty() => {
                                                    "no source".into()
                                                }
                                                None => "compiling…".into(),
                                            })
                                            .flex_1(),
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
                                    page::problem(format!("line {}: {}", x.line, x.message))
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
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::editor_bg())
            .child(page::measure(&self.width, NARROW))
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
                                    muted(
                                        "One cheat per #Name, [Name] or name line above its codes.",
                                    )
                                    .flex_1(),
                                )
                                .child(
                                    tool(
                                        "cm-paste-cancel",
                                        icons::CLOSE,
                                        Some("Cancel".into()),
                                        true,
                                        false,
                                    )
                                    .on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.paste_open = false;
                                            cx.notify();
                                        },
                                    )),
                                )
                                .child(
                                    tool(
                                        "cm-paste-add",
                                        icons::ADD,
                                        Some("Add".into()),
                                        true,
                                        true,
                                    )
                                    .on_click(
                                        cx.listener(|this, _, window, cx| this.paste(window, cx)),
                                    ),
                                ),
                        ),
                )
            })
            .when_some(self.message.clone(), |d, (text, error)| {
                d.child(
                    div()
                        .px(px(10.))
                        .py(px(5.))
                        .border_b_1()
                        .border_color(theme::widget_border())
                        .text_color(if error {
                            rgb(0xf48771)
                        } else {
                            theme::description_foreground()
                        })
                        .child(text),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(list_pane)
                    .child(editor),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(code: u32) -> Code {
        Code { code, value: 1 }
    }

    #[test]
    fn says_what_the_engine_holds() {
        let (a, b) = (code(0x2010_0000), code(0x2010_0004));
        assert_eq!(engine_state(None, Some(&[a])), Engine::Off);
        assert_eq!(engine_state(Some(&[a, b]), Some(&[a, b])), Engine::On);
        assert_eq!(engine_state(Some(&[a, b]), Some(&[a])), Engine::Changed);
        assert_eq!(engine_state(Some(&[]), Some(&[a])), Engine::Unknown);
        // It does not compile any more.
        assert_eq!(engine_state(Some(&[a]), None), Engine::Changed);
        let held: &[Code] = &[a];
        assert_eq!(mark(true, Some(held), Some(&[a])), Mark::Held);
        assert_eq!(mark(true, Some(held), Some(&[b])), Mark::Waiting);
        assert_eq!(mark(true, None, Some(&[a])), Mark::Waiting);
        assert_eq!(mark(false, Some(held), Some(&[a])), Mark::Stale);
        assert_eq!(mark(false, Some(held), Some(&[b])), Mark::None);
    }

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
