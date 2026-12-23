//! Quick save and load: nine numbered slots per game, one of them the current one, which Quick Save (F7) and Quick
//! Load (F8) use. The emulator writes each state to a file of its own in Studio's folder
//! (`states/slots/<console>/<game>/`), with the screen as a picture beside it and `slot-3.json` naming both:
//!
//!   { "taken": 1764600000000, "title": "SOCOM II", "emulator": "Ps2Emulator 0.1.0",
//!     "state": "slot-3-1764600000000.state", "picture": "slot-3-1764600000000.png" }
//!
//! A save is a new file, and the slot turns to it only once it is whole: one that fails leaves the slot as it was.
//! Loading first keeps the state of that moment in a slot of its own (Undo Load), so progress loaded over by
//! accident can be got back; undoing keeps one too, so it can itself be undone.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};

use gpui_kit::{
    AnyElement, App, AsyncApp, Global, InteractiveElement, IntoElement, ParentElement, RenderImage,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, img, prelude::FluentBuilder, px,
    rgb,
};
use serde_json::{Value, json};

use super::{
    cdp::{self, Cdp, pb},
    run_info, snapshots,
    target::{self, State},
};
use crate::{
    base::{icons, safe_file, storage},
    platform::{
        commands::{self, Command, RunCommand},
        keybindings,
        menus::{self, MenuEntry},
        notifications,
    },
    theme,
    workbench::{
        page, parts,
        quick_input::{self, QuickPickItem},
    },
};

pub const SAVE: &str = "console.quickSave";
pub const LOAD: &str = "console.quickLoad";
pub const UNDO: &str = "console.undoLoad";
const CHOOSE: &str = "console.chooseStateSlot";
pub const SHOW: &str = "console.showStateSlots";
const NEXT: &str = "console.nextStateSlot";
const PREVIOUS: &str = "console.previousStateSlot";

/// Each game's current slot, by its folder ("ps2/SCUS-97275").
const CURRENT: &str = "console.stateSlots";
const SLOTS: u8 = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Slot {
    Numbered(u8),
    /// The state from just before the last load.
    Undo,
}

impl Slot {
    fn file(self) -> String {
        match self {
            Slot::Numbered(n) => format!("slot-{n}"),
            Slot::Undo => "undo".into(),
        }
    }
    fn all() -> impl Iterator<Item = Slot> {
        (1..=SLOTS).map(Slot::Numbered).chain([Slot::Undo])
    }
}

/// What a slot holds; the files are in the game's folder.
#[derive(Clone, Debug, Default, PartialEq)]
struct Saved {
    /// Milliseconds since 1970.
    taken: u64,
    title: String,
    emulator: String,
    state: String,
    picture: Option<String>,
}

// ── On disk ──────────────────────────────────────────────────────────────────

/// A game's folder: its console's id, then its serial, else its hash, else its title, made safe for a folder name.
/// With no game (the BIOS alone) the states are the console's own.
fn game_folder(console: &str, serial: &str, sha1: &str, title: &str) -> String {
    let safe = |text: &str| -> String {
        text.trim()
            .chars()
            .map(|c| match c {
                c if c.is_alphanumeric() || c == '-' => c,
                _ => '_',
            })
            .take(80)
            .collect()
    };
    let serial = super::game_art::normalize_serial(serial);
    let game = [serial.as_str(), sha1, title]
        .into_iter()
        .map(safe)
        .find(|t| !t.is_empty())
        .unwrap_or_else(|| "no-game".into());
    let console = Some(safe(console)).filter(|c| !c.is_empty());
    format!("{}/{game}", console.as_deref().unwrap_or("console"))
}

fn root() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("CodeDesignerStudio")
        .join("states")
        .join("slots")
}

/// A file name from the slot's json, never a path out of its folder.
fn own_name(v: &Value) -> Option<String> {
    Path::new(v.as_str()?)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
}

fn read_slot(folder: &Path, slot: Slot) -> Option<Saved> {
    let text = std::fs::read(folder.join(format!("{}.json", slot.file()))).ok()?;
    let v: Value = serde_json::from_slice(&text).ok()?;
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let saved = Saved {
        taken: v["taken"].as_u64().unwrap_or(0),
        title: s("title"),
        emulator: s("emulator"),
        state: own_name(&v["state"])?,
        picture: own_name(&v["picture"]),
    };
    folder.join(&saved.state).is_file().then_some(saved)
}

fn read_slots(folder: &Path) -> HashMap<Slot, Saved> {
    Slot::all()
        .filter_map(|s| Some((s, read_slot(folder, s)?)))
        .collect()
}

/// Turns the slot to `saved`, whose files are whole, and removes those it held before.
fn commit(folder: &Path, slot: Slot, saved: &Saved) -> Result<(), String> {
    let info = json!({
        "taken": saved.taken, "title": saved.title, "emulator": saved.emulator, "state": saved.state,
        "picture": saved.picture,
    });
    let text = format!(
        "{}\n",
        serde_json::to_string_pretty(&info).unwrap_or_default()
    );
    let name = slot.file();
    safe_file::write(&folder.join(format!("{name}.json")), text.as_bytes())
        .map_err(|e| e.to_string())?;
    // Also what a save cut short (Studio or the emulator ended) left behind.
    let prefix = format!("{name}-");
    for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let file = e.file_name().to_string_lossy().into_owned();
        if file.starts_with(&prefix) && file != saved.state && saved.picture.as_ref() != Some(&file)
        {
            let _ = std::fs::remove_file(e.path());
        }
    }
    Ok(())
}

/// Removes the files of a save that is not kept.
fn discard(folder: &Path, saved: &Saved) {
    let _ = std::fs::remove_file(folder.join(&saved.state));
    if let Some(p) = &saved.picture {
        let _ = std::fs::remove_file(folder.join(p));
    }
}

/// The game a save or load is for, as it was when asked for.
#[derive(Clone)]
struct Now {
    cdp: Cdp,
    folder: PathBuf,
    title: String,
    emulator: String,
}

/// Has the emulator write a new state for `slot`, which it does not hold until `commit`.
async fn write_state(now: &Now, slot: Slot) -> Result<Saved, String> {
    std::fs::create_dir_all(&now.folder).map_err(|e| e.to_string())?;
    let taken = snapshots::now_ms();
    let mut saved = Saved {
        taken,
        title: now.title.clone(),
        emulator: now.emulator.clone(),
        state: format!("{}-{taken}.state", slot.file()),
        picture: None,
    };
    let path = now.folder.join(&saved.state);
    let result = now
        .cdp
        .state_client()
        .save(pb::SaveStateRequest {
            target: Some(pb::save_state_request::Target::Path(
                path.display().to_string(),
            )),
            with_screenshot: false,
        })
        .await
        .map_err(|e| cdp::describe(&e))
        .and_then(|_| match std::fs::metadata(&path) {
            Ok(m) if m.len() > 0 => Ok(()),
            // An emulator on another machine writes it there.
            _ => Err("the emulator wrote no file on this machine".into()),
        });
    if let Err(e) = result {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    let picture = format!("{}-{taken}.png", slot.file());
    if let Some((png, _)) = snapshots::screenshot_png(&now.cdp).await
        && std::fs::write(now.folder.join(&picture), png).is_ok()
    {
        saved.picture = Some(picture);
    }
    Ok(saved)
}

async fn save(now: Now, slot: Slot) -> Result<Saved, String> {
    let saved = write_state(&now, slot).await?;
    match commit(&now.folder, slot, &saved) {
        Ok(()) => Ok(saved),
        Err(e) => {
            discard(&now.folder, &saved);
            Err(e)
        }
    }
}

/// Why nothing was loaded.
enum NotLoaded {
    /// The slot holds no state.
    Empty,
    /// The state from before could not be kept, so the load was not tried.
    NotKept(String),
    Failed(String),
}

/// Loads `slot`'s state, first keeping the present one for Undo Load when `keep` is set. Answers what was loaded, and
/// when the one kept was taken.
async fn load(now: Now, slot: Slot, keep: bool) -> Result<(Saved, Option<u64>), NotLoaded> {
    let wanted = read_slot(&now.folder, slot).ok_or(NotLoaded::Empty)?;
    let before = match keep {
        true => Some(
            write_state(&now, Slot::Undo)
                .await
                .map_err(NotLoaded::NotKept)?,
        ),
        false => None,
    };
    let path = now.folder.join(&wanted.state);
    let loaded = now
        .cdp
        .state_client()
        .load(pb::LoadStateRequest {
            source: Some(pb::load_state_request::Source::Path(
                path.display().to_string(),
            )),
        })
        .await
        .map_err(|e| NotLoaded::Failed(cdp::describe(&e)));
    match (loaded, before) {
        (Ok(_), Some(before)) => {
            // Undoing a load ends here too: what it loaded goes, the state it left takes its place.
            if commit(&now.folder, Slot::Undo, &before).is_err() {
                discard(&now.folder, &before);
                return Ok((wanted, None));
            }
            Ok((wanted, Some(before.taken)))
        }
        (Ok(_), None) => Ok((wanted, None)),
        (Err(e), before) => {
            // Nothing was loaded over: the undo slot keeps what it had.
            if let Some(before) = before {
                discard(&now.folder, &before);
            }
            Err(e)
        }
    }
}

// ── What the views show ──────────────────────────────────────────────────────

#[derive(Default)]
struct Slots {
    /// The folder `slots` was read from.
    folder: PathBuf,
    slots: HashMap<Slot, Saved>,
    pictures: HashMap<PathBuf, Option<Arc<RenderImage>>>,
    /// What is being done ("Slot 3 is being saved."): one thing at a time.
    busy: Option<String>,
    /// Whether the Game view shows the row of slots.
    open: bool,
}

impl Global for Slots {}

/// The connected game's folder under [`root`]; None while there is none.
fn key(cx: &App) -> Option<String> {
    if target::console(cx).is_none_or(|c| c.state != State::Connected) {
        return None;
    }
    let d = target::description(cx)?;
    let g = d.game.clone().unwrap_or_default();
    let console = d.system.as_ref().map(|s| s.id.as_str()).unwrap_or_default();
    Some(game_folder(console, &g.serial, &g.sha1, &g.title))
}

fn now(cx: &App) -> Option<Now> {
    let d = target::description(cx)?;
    let title = run_info::loaded_game(cx)
        .map(|g| g.title)
        .or_else(|| d.system.as_ref().map(|s| s.name.clone()))
        .unwrap_or_default();
    Some(Now {
        cdp: target::connection(cx)?,
        folder: root().join(key(cx)?),
        title,
        emulator: target::console(cx)?
            .hello
            .as_ref()
            .map(|h| format!("{} {}", h.emulator_name, h.emulator_version))
            .unwrap_or_default(),
    })
}

fn current(cx: &App) -> u8 {
    key(cx)
        .and_then(|k| storage::get(CURRENT)?[k.as_str()].as_u64())
        .filter(|n| (1..=u64::from(SLOTS)).contains(n))
        .unwrap_or(1) as u8
}

fn set_current(slot: u8, cx: &mut App) {
    let Some(key) = key(cx) else { return };
    let mut all = match storage::get(CURRENT) {
        Some(Value::Object(all)) => all,
        _ => Default::default(),
    };
    all.insert(key, slot.into());
    storage::set(CURRENT, Value::Object(all));
    cx.refresh_windows();
}

/// As `set_current`, saying which slot it is now unless the Game view shows it.
fn turn_to(slot: u8, cx: &mut App) {
    set_current(slot, cx);
    refresh(cx, move |cx| {
        if cx.default_global::<Slots>().open {
            return;
        }
        let holds = match held(cx, Slot::Numbered(slot)) {
            Some(s) => format!("saved {}", when(s.taken)),
            None => "empty".into(),
        };
        notifications::info(cx, format!("State slot {slot} ({holds})."));
    });
}

fn held(cx: &App, slot: Slot) -> Option<Saved> {
    cx.try_global::<Slots>()?.slots.get(&slot).cloned()
}

/// A time as a slot shows it: the time of day, with the date when it was another day.
fn when(ms: u64) -> String {
    let (stamp, today) = (
        snapshots::local_stamp(ms),
        snapshots::local_stamp(snapshots::now_ms()),
    );
    if stamp[..10] == today[..10] {
        stamp[11..].to_owned()
    } else {
        stamp[..16].to_owned()
    }
}

/// Reads the game's slots again, off the UI thread, with the pictures not read yet.
fn refresh(cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    let Some(folder) = key(cx).map(|k| root().join(k)) else {
        return;
    };
    let state = cx.default_global::<Slots>();
    if state.folder != folder {
        state.slots.clear();
        state.folder = folder.clone();
    }
    let known: Vec<PathBuf> = state.pictures.keys().cloned().collect();
    let read = cx.background_executor().spawn(async move {
        let slots = read_slots(&folder);
        let pictures: Vec<_> = slots
            .values()
            .filter_map(|s| Some(folder.join(s.picture.as_ref()?)))
            .filter(|p| !known.contains(p))
            .map(|p| {
                let image = thumbnail(&p);
                (p, image)
            })
            .collect();
        (folder, slots, pictures)
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let (folder, slots, pictures) = read.await;
        cx.update(|cx| {
            let state = cx.default_global::<Slots>();
            // Another game started meanwhile: its own reading is on its way.
            if state.folder != folder {
                return;
            }
            state.slots = slots;
            state.pictures.extend(pictures);
            let shown: Vec<PathBuf> = state
                .slots
                .values()
                .filter_map(|s| Some(folder.join(s.picture.as_ref()?)))
                .collect();
            let old: Vec<PathBuf> = state
                .pictures
                .keys()
                .filter(|p| !shown.contains(p))
                .cloned()
                .collect();
            let old: Vec<_> = old
                .iter()
                .filter_map(|p| state.pictures.remove(p).flatten())
                .collect();
            for image in old {
                cx.drop_image(image, None);
            }
            then(cx);
            cx.refresh_windows();
        });
    })
    .detach();
}

const PICTURE: (f32, f32) = (84., 63.);

/// The picture at twice the size it is drawn, for a scaled display.
fn thumbnail(path: &Path) -> Option<Arc<RenderImage>> {
    let picture = image::open(path).ok()?.to_rgb8();
    let (w, h) = ((PICTURE.0 * 2.) as u32, (PICTURE.1 * 2.) as u32);
    let small = image::imageops::resize(&picture, w, h, image::imageops::FilterType::Triangle);
    let mut bgra = image::DynamicImage::ImageRgb8(small).to_rgba8();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(bgra)
    ])))
}

// ── Saving and loading ───────────────────────────────────────────────────────

/// Whether something can be done now: says so when the emulator cannot do it, or is still at the last thing.
fn ready(capability: &str, what: &str, cx: &mut App) -> Option<Now> {
    let now = now(cx)?;
    if !target::has_capability(cx, capability) {
        let name = Some(now.emulator)
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "This emulator".into());
        notifications::info(cx, format!("{name} cannot {what} states."));
        return None;
    }
    if let Some(busy) = cx.default_global::<Slots>().busy.clone() {
        notifications::info(cx, busy);
        return None;
    }
    Some(now)
}

fn set_busy(busy: Option<String>, cx: &mut App) {
    cx.default_global::<Slots>().busy = busy;
    cx.refresh_windows();
}

fn quick_save(cx: &mut App) {
    let slot = current(cx);
    let Some(now) = ready("state.save", "save", cx) else {
        return;
    };
    set_busy(Some(format!("Slot {slot} is still being saved.")), cx);
    let task = cdp::run(save(now, Slot::Numbered(slot)));
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await.and_then(|r| r);
        cx.update(|cx| {
            set_busy(None, cx);
            match result {
                Ok(s) => notifications::info(
                    cx,
                    format!("Saved {} to slot {slot}, {}.", s.title, when(s.taken)),
                ),
                Err(e) => target::log(
                    cx,
                    format!(
                        "[error] Slot {slot} was not saved: {e}. What it held before is still there."
                    ),
                ),
            }
            refresh(cx, |_| {});
        });
    })
    .detach();
}

fn load_slot(slot: Slot, keep: bool, cx: &mut App) {
    let Some(now) = ready("state.load", "load", cx) else {
        return;
    };
    // An emulator that loads but does not save states has nothing to undo with.
    let keep = keep && target::has_capability(cx, "state.save");
    set_busy(Some("A state is still being loaded.".into()), cx);
    let task = cdp::run(async move { Ok(load(now, slot, keep).await) });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task
            .await
            .and_then(|r: Result<_, String>| r)
            .unwrap_or_else(|e| Err(NotLoaded::Failed(e)));
        cx.update(|cx| {
            set_busy(None, cx);
            // Its memory, registers and place are others now.
            if result.is_ok() {
                target::refresh_status(cx);
            }
            say_loaded(slot, result, cx);
            refresh(cx, |_| {});
        });
    })
    .detach();
}

fn say_loaded(slot: Slot, result: Result<(Saved, Option<u64>), NotLoaded>, cx: &mut App) {
    match (result, slot) {
        (Ok((s, kept)), Slot::Numbered(n)) => {
            let text = format!("Loaded slot {n}, saved {}.", when(s.taken));
            match kept {
                // The button is for this load: once it is undone, or another came after it, it does nothing.
                Some(kept) => {
                    notifications::with_action(cx, text, "Undo Load", move |window, cx| {
                        if held(cx, Slot::Undo).is_some_and(|s| s.taken == kept) {
                            commands::execute(UNDO, window, cx);
                        } else {
                            notifications::info(cx, "That load is not the last one any more.");
                        }
                    })
                }
                None => notifications::info(cx, text),
            }
        }
        (Ok((s, _)), Slot::Undo) => notifications::info(
            cx,
            format!(
                "Went back to {}, before the last load. Undo Load again returns.",
                when(s.taken)
            ),
        ),
        (Err(NotLoaded::Empty), Slot::Numbered(n)) => {
            let key = keybindings::label(cx, SAVE).unwrap_or_else(|| "Quick Save".into());
            notifications::info(cx, format!("Slot {n} is empty: {key} saves to it."));
        }
        (Err(NotLoaded::Empty), Slot::Undo) => {
            notifications::info(cx, "There is no load of this game to undo.")
        }
        (Err(NotLoaded::NotKept(e)), _) => notifications::with_action(
            cx,
            format!(
                "Nothing was loaded: the game as it is now could not be kept for Undo Load ({e})."
            ),
            "Load Anyway",
            move |_, cx| load_slot(slot, false, cx),
        ),
        (Err(NotLoaded::Failed(e)), _) => {
            let what = match slot {
                Slot::Numbered(n) => format!("Slot {n}"),
                Slot::Undo => "The state from before the last load".into(),
            };
            target::log(cx, format!("[error] {what} was not loaded: {e}"));
        }
    }
}

fn step(by: i8, cx: &mut App) {
    let next = (i16::from(current(cx)) - 1 + i16::from(by)).rem_euclid(i16::from(SLOTS)) + 1;
    turn_to(next as u8, cx);
}

/// Choose State Slot…: the nine, with when each was saved.
fn choose(window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    refresh(cx, move |cx| {
        let at = current(cx);
        let items = (1..=SLOTS)
            .map(|n| {
                let holds = match held(cx, Slot::Numbered(n)) {
                    Some(s) => format!("saved {}", snapshots::local_stamp(s.taken)),
                    None => "empty".into(),
                };
                let mark = if n == at { "  (current)" } else { "" };
                QuickPickItem {
                    label: format!("Slot {n}  {holds}{mark}").into(),
                    keys: None,
                    keywords: vec![],
                    run: RunCommand::with_arg(CHOOSE, n.to_string()),
                }
            })
            .collect();
        // Deferred: the window may be what asked for this.
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                quick_input::show(
                    "Quick Save and Quick Load use which slot?",
                    items,
                    window,
                    cx,
                )
            });
        });
    });
}

// ── The row in the Game view ─────────────────────────────────────────────────

pub fn is_open(cx: &App) -> bool {
    cx.try_global::<Slots>().is_some_and(|s| s.open)
}

/// The slots with their pictures and times, and what to do with the current one; None unless Save States is on.
pub fn row(cx: &mut App) -> Option<AnyElement> {
    if !is_open(cx) || !target::is_connected(cx) {
        return None;
    }
    let folder = key(cx).map(|k| root().join(k))?;
    if cx.default_global::<Slots>().folder != folder {
        refresh(cx, |_| {});
    }
    let at = current(cx);
    let state = cx.default_global::<Slots>();
    let idle = state.busy.is_none();
    let undo = state.slots.contains_key(&Slot::Undo);
    let full = state.slots.contains_key(&Slot::Numbered(at));
    let tiles: Vec<AnyElement> = (1..=SLOTS)
        .map(|n| {
            let saved = state.slots.get(&Slot::Numbered(n));
            let picture = saved
                .and_then(|s| state.pictures.get(&folder.join(s.picture.as_ref()?)))
                .cloned()
                .flatten();
            tile(n, n == at, saved.map(|s| when(s.taken)), picture)
        })
        .collect();
    let tool = |id: &'static str, glyph, label: &str, on: bool, command: &'static str| {
        page::tool(id, glyph, Some(label.into()), on, false)
            .tooltip(parts::command_tooltip(label.to_owned(), command))
            .when(on, |d| {
                d.on_click(move |_, window, cx| commands::execute(command, window, cx))
            })
    };
    Some(
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .py(px(6.))
            .bg(theme::editor_bg())
            .border_b_1()
            .border_color(theme::widget_border())
            .text_size(px(12.))
            .children(tiles)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(tool("state-save", icons::SAVE, "Quick Save", idle, SAVE))
                    .child(tool(
                        "state-load",
                        icons::FOLDER_OPENED,
                        "Quick Load",
                        idle && full,
                        LOAD,
                    ))
                    .child(tool(
                        "state-undo",
                        icons::DISCARD,
                        "Undo Load",
                        idle && undo,
                        UNDO,
                    )),
            )
            .into_any_element(),
    )
}

fn tile(
    n: u8,
    current: bool,
    saved: Option<String>,
    picture: Option<Arc<RenderImage>>,
) -> AnyElement {
    let empty = saved.is_none();
    div()
        .id(("state-slot", usize::from(n)))
        .flex_none()
        .flex()
        .flex_col()
        .rounded(px(4.))
        .overflow_hidden()
        .border_1()
        .border_color(if current {
            theme::focus_border()
        } else {
            theme::widget_border()
        })
        .cursor_pointer()
        .hover(|s| s.bg(theme::list_hover()))
        .child(
            div()
                .w(px(PICTURE.0))
                .h(px(PICTURE.1))
                .bg(rgb(0x000000))
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::description_foreground())
                .map(|d| match picture {
                    Some(p) => d.child(img(p).size_full().object_fit(gpui_kit::ObjectFit::Fill)),
                    None => d.child(if empty { "Empty" } else { "No picture" }),
                }),
        )
        .child(
            div()
                .w(px(PICTURE.0))
                .px(px(4.))
                .flex()
                .gap(px(4.))
                .text_size(px(11.))
                .child(n.to_string())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(theme::description_foreground())
                        // The day alone when it was not today: the time does not fit beside it.
                        .children(
                            saved.map(|s| s.split(' ').next().unwrap_or_default().to_owned()),
                        ),
                ),
        )
        .on_click(move |_, _, cx| set_current(n, cx))
        .into_any_element()
}

pub fn activate(cx: &mut App) {
    let connected = |cx: &App| target::is_connected(cx);
    let list: [(Command, Option<&str>, Option<f32>); 7] = [
        (
            Command::new(SAVE, "Quick Save", |_, cx| quick_save(cx)),
            Some("f7"),
            Some(1.),
        ),
        (
            Command::new(LOAD, "Quick Load", |_, cx| {
                load_slot(Slot::Numbered(current(cx)), true, cx)
            }),
            Some("f8"),
            Some(2.),
        ),
        (
            Command::new(UNDO, "Undo Load", |_, cx| load_slot(Slot::Undo, true, cx)),
            Some("shift+f8"),
            Some(3.),
        ),
        (
            Command::with_arg(CHOOSE, "Choose State Slot…", |arg, window, cx| match arg
                .and_then(|a| a.parse::<u8>().ok())
            {
                Some(n) if (1..=SLOTS).contains(&n) => turn_to(n, cx),
                _ => choose(window, cx),
            }),
            Some("shift+f7"),
            Some(4.),
        ),
        (
            Command::new(NEXT, "Next State Slot", |_, cx| step(1, cx)),
            None,
            None,
        ),
        (
            Command::new(PREVIOUS, "Previous State Slot", |_, cx| step(-1, cx)),
            None,
            None,
        ),
        (
            Command::new(SHOW, "Show Save States in the Game View", |window, cx| {
                let state = cx.default_global::<Slots>();
                state.open = !state.open;
                if state.open {
                    refresh(cx, |_| {});
                    commands::execute("console.openGame", window, cx);
                }
            }),
            None,
            None,
        ),
    ];
    for (command, key, order) in list {
        let id = command.id.clone();
        commands::register(cx, command.category("Run").enabled(connected));
        if let Some(key) = key {
            keybindings::register(cx, key, &id);
        }
        if let Some(order) = order {
            menus::register(cx, MenuEntry::new("run", "2_states", order, id));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cds-slots-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn written(dir: &Path, slot: Slot, taken: u64) -> Saved {
        let saved = Saved {
            taken,
            title: "Game".into(),
            emulator: "Ps2Emulator 0.1.0".into(),
            state: format!("{}-{taken}.state", slot.file()),
            picture: Some(format!("{}-{taken}.png", slot.file())),
        };
        std::fs::write(dir.join(&saved.state), taken.to_string()).unwrap();
        std::fs::write(dir.join(saved.picture.as_ref().unwrap()), "png").unwrap();
        saved
    }

    #[test]
    fn a_slot_turns_to_a_new_state_only_when_it_is_whole() {
        let dir = folder("commit");
        let (one, undo) = (Slot::Numbered(1), Slot::Undo);
        let first = written(&dir, one, 10);
        commit(&dir, one, &first).unwrap();
        commit(&dir, undo, &written(&dir, undo, 5)).unwrap();
        // A save that did not finish: the slot still holds the first.
        let cut_short = written(&dir, one, 20);
        assert_eq!(read_slot(&dir, one), Some(first.clone()));
        discard(&dir, &cut_short);
        assert!(!dir.join(&cut_short.state).exists());
        // One that did takes its place, and what an earlier one left goes with the old files.
        written(&dir, one, 25);
        let second = written(&dir, one, 30);
        commit(&dir, one, &second).unwrap();
        let slots = read_slots(&dir);
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[&one], second);
        assert_eq!(slots[&undo].taken, 5);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 6);
        // A state taken away by hand leaves the slot empty.
        std::fs::remove_file(dir.join(&second.state)).unwrap();
        assert_eq!(read_slot(&dir, one), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_slot_reads_only_files_of_its_folder() {
        let dir = folder("names");
        std::fs::write(dir.join("a.state"), "x").unwrap();
        std::fs::write(
            dir.join("slot-2.json"),
            r#"{"taken":1,"state":"..\\..\\a.state"}"#,
        )
        .unwrap();
        let saved = read_slot(&dir, Slot::Numbered(2)).unwrap();
        assert_eq!((saved.state.as_str(), saved.picture), ("a.state", None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn each_game_has_a_folder_of_its_own() {
        assert_eq!(
            game_folder("ps2", "SCUS_972.75", "ab12", "SOCOM II"),
            "ps2/SCUS-97275"
        );
        assert_eq!(game_folder("xbox", "", "ab12", "Halo"), "xbox/ab12");
        assert_eq!(game_folder("nds", "", "", "A/B: C"), "nds/A_B__C");
        assert_eq!(game_folder("ps2", "", "", ""), "ps2/no-game");
        assert_eq!(game_folder("", "..", "", ""), "console/__");
    }
}
