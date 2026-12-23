//! The Memory Card browser: what is on a PS2 memory card, a card file or a folder card. The saves with their icons,
//! titles, sizes and dates; the selected one as the console's browser shows it, with its files. Export writes a save
//! as a .psu, or one of its files; Import takes save files of any tool and folders of files, also dropped on the page;
//! Delete takes a save off; an empty card can be formatted. The PS2 pack's `memoryCardEditor.ts`.
//!
//! A card file opens here from the Explorer and File > Open, by the pack's `fileEditors`.
//!
//! The card is changed on disk (memory_card_files.rs), so not while an emulator has it inserted: that one keeps the
//! card in memory and writes all of it back later.

use std::path::{Path, PathBuf};

use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, ExternalPaths, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, PathPromptOptions,
    PromptLevel, Render, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled,
    Subscription, UniformListScrollHandle, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, relative, rgb, uniform_list,
};

use super::{
    cdp::{self, pb},
    cheats::plural,
    memory_card::{self, Change, Save, SaveFile},
    memory_card_files::{self as files, Opened, host_name},
    save_formats, save_icon,
    save_icon_view::{self, SaveIcons, Stage},
    setup, target,
};
use crate::{
    base::{
        icons::{self, icon},
        safe_file, storage,
    },
    contrib::files as text_files,
    platform::{
        commands::{self, Command},
        contributions::{self, EditorInput, EditorInstance, EditorTitleAction},
        dialogs,
        menus::{self, MenuEntry},
    },
    theme,
    workbench::{editors, page, parts},
};

const MEMORY_CARDS: &str = "console.memoryCardBrowser";
/// The folder last exported to, where the next export dialog starts.
const FOLDER_KEY: &str = "memoryCards.exportFolder";
const ERROR: u32 = 0xf48771;
const WARNING: u32 = 0xcca700;
/// More than any card holds.
const MAX_SAVE: u64 = 64 << 20;

pub fn register(cx: &mut App) {
    contributions::register_editor_type(cx, MEMORY_CARDS, |input, window, cx| {
        let path = (input.resource != MEMORY_CARDS).then(|| PathBuf::from(input.resource.as_ref()));
        let view = cx.new(|cx| MemoryCards::new(path, window, cx));
        let mut instance = EditorInstance::new(view.clone());
        instance.focus = Some(std::rc::Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    // The PS2 pack's `fileEditors` name it: a card file, or a folder card, opens in it.
    contributions::register_named_editor(cx, "ps2.memoryCard", |path| input(Some(path)));
    contributions::register_editor_title_action(
        cx,
        EditorTitleAction {
            command: text_files::REOPEN_AS_TEXT,
            icon: icons::FILE_BINARY,
            title: "Reopen as Bytes",
            when: std::rc::Rc::new(|i| i.type_id == MEMORY_CARDS && i.resource != MEMORY_CARDS),
        },
    );
    commands::register(
        cx,
        Command::with_arg(
            MEMORY_CARDS,
            "PS2 Memory Card Browser",
            |arg, window, cx| {
                show(
                    arg.map(|a| PathBuf::from(a.as_ref())).as_deref(),
                    window,
                    cx,
                )
            },
        )
        .category("Run"),
    );
    menus::register(
        cx,
        MenuEntry::new("view", "1_game", 3.1, MEMORY_CARDS).in_submenu(super::EMULATOR_MENU),
    );
    menus::register(cx, MenuEntry::new("run", "4_views", 3., MEMORY_CARDS));
}

/// The editor of a card, or the page that asks for one.
fn input(path: Option<&Path>) -> EditorInput {
    EditorInput {
        type_id: MEMORY_CARDS,
        resource: path
            .map_or_else(|| MEMORY_CARDS.into(), |p| p.display().to_string())
            .into(),
        title: path
            .and_then(Path::file_name)
            .map_or_else(
                || "PS2 Memory Cards".into(),
                |n| n.to_string_lossy().into_owned(),
            )
            .into(),
        icon: icons::SAVE,
        // Its folder, which tells tabs of the same name apart.
        description: path
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .map(|n| n.to_string_lossy().into_owned().into()),
    }
}

/// Opens the browser, on `path` when given.
pub fn show(path: Option<&Path>, window: &mut Window, cx: &mut App) {
    editors::open_editor(input(path), true, window, cx);
}

/// The slot of the running emulator `path` is in, by its name. `same` tells two paths of one file.
pub(super) fn slot_with(
    slots: &[pb::StorageSlot],
    path: &Path,
    same: impl Fn(&Path, &Path) -> bool,
) -> Option<String> {
    slots
        .iter()
        .find(|s| {
            s.current
                .as_ref()
                .is_some_and(|m| !m.path.is_empty() && same(Path::new(&m.path), path))
        })
        .map(|s| s.name.clone())
}

/// By their text only: for drawing, which does not wait for the disk.
pub(super) fn same_text(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    plain(a) == plain(b)
}

pub(super) fn same_file(a: &Path, b: &Path) -> bool {
    same_text(a, b)
        || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// What the connected emulator says is in its slots (as of its last description).
pub(super) fn known_slots(cx: &App) -> &[pb::StorageSlot] {
    target::description(cx)
        .filter(|_| target::is_connected(cx))
        .map(|d| d.storage.as_slice())
        .unwrap_or_default()
}

/// Files of the running PS2 emulator's slots of one kind, to open with a click.
pub(super) fn inserted(cx: &App, kind: pb::StorageKind) -> Vec<(String, PathBuf)> {
    if !target::description(cx)
        .and_then(|d| d.system.as_ref())
        .is_some_and(|s| s.id == "ps2")
    {
        return Vec::new();
    }
    known_slots(cx)
        .iter()
        .filter(|s| s.kind == kind as i32)
        .filter_map(|s| {
            let m = s.current.as_ref().filter(|m| !m.path.is_empty())?;
            Some((s.name.clone(), PathBuf::from(&m.path)))
        })
        .collect()
}

/// A size as the pack's page gives it.
fn size(n: usize) -> String {
    if n >= 1 << 20 {
        let mb = format!("{:.2}", n as f64 / (1 << 20) as f64);
        format!("{} MB", mb.trim_end_matches('0').trim_end_matches('.'))
    } else {
        format!("{} KB", n.div_ceil(1024))
    }
}

/// A file dropped or picked, or a folder with a save's files.
fn read_source(path: &Path) -> Result<Save, String> {
    let fail = |e: std::io::Error| format!("It cannot be read: {e}");
    let meta = std::fs::metadata(path).map_err(fail)?;
    if !meta.is_dir() {
        if meta.len() > MAX_SAVE {
            return Err("It is larger than a memory card, so it is not a save.".into());
        }
        return save_formats::read_save(&std::fs::read(path).map_err(fail)?);
    }
    let (mut own, mut left) = (Vec::new(), MAX_SAVE);
    for item in std::fs::read_dir(path).map_err(fail)? {
        let item = item.map_err(fail)?;
        let meta = item.metadata().map_err(fail)?;
        if meta.is_file() {
            left = left
                .checked_sub(meta.len())
                .ok_or("Its files are more than a memory card holds.")?;
            own.push((
                item.file_name().to_string_lossy().into_owned(),
                std::fs::read(item.path()).map_err(fail)?,
            ));
        }
    }
    own.sort_by(|a, b| a.0.cmp(&b.0));
    let folder = path.file_name().unwrap_or_default().to_string_lossy();
    save_formats::from_files(&folder, own)
}

/// What the list shows of a save, worked out once when the card is read.
struct Look {
    name: String,
    title: Option<String>,
    icons: SaveIcons,
}

impl Look {
    fn of(save: &Save) -> Self {
        let file = |name: &str| {
            save.files
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case(name))
        };
        let sys = file("icon.sys")
            .ok_or_else(|| "No icon.sys in this save.".to_owned())
            .and_then(|f| save_icon::parse_icon_sys(&f.data));
        Self {
            name: save.name(),
            title: save.title(),
            icons: save_icon_view::icons_of(sys, |name| Some(file(name)?.data.clone())),
        }
    }

    /// Its title, or its folder's name.
    fn called(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.name)
    }

    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || self.name.to_lowercase().contains(query)
            || self
                .title
                .as_ref()
                .is_some_and(|t| t.to_lowercase().contains(query))
    }
}

struct Shown {
    card: Opened,
    looks: Vec<Look>,
}

fn look(card: Opened) -> Shown {
    Shown {
        looks: card.contents.saves.iter().map(Look::of).collect(),
        card,
    }
}

/// How a round of changes went: the card as it is now, what was done, what was not.
struct Changed {
    shown: Shown,
    backup: Option<PathBuf>,
    done: Vec<String>,
    failed: Vec<String>,
}

pub struct MemoryCards {
    focus: FocusHandle,
    query: Entity<InputState>,
    stage: Entity<Stage>,
    /// None for the page that asks for a card.
    path: Option<PathBuf>,
    shown: Option<Shown>,
    /// The file is an empty card, which can be formatted.
    unformatted: bool,
    selected: Option<String>,
    /// Which of its icons: in the list, copying, deleting.
    which: usize,
    /// What is being done, while something is.
    busy: Option<&'static str>,
    message: Option<(String, bool)>,
    /// The backup made before this page's first change.
    backup: Option<PathBuf>,
    list: UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}

const READING: &str = "Reading the card…";
const WRITING: &str = "Writing the card…";

impl MemoryCards {
    fn new(path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter saves"));
        let subscriptions = vec![cx.subscribe(&query, |_, _, _: &InputEvent, cx| cx.notify())];
        cx.on_release(|this, cx| this.release(cx)).detach();
        let mut this = Self {
            focus: cx.focus_handle(),
            query,
            stage: cx.new(|cx| Stage::new(icons::SAVE, cx)),
            path,
            shown: None,
            unformatted: false,
            selected: None,
            which: 0,
            busy: None,
            message: None,
            backup: None,
            list: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        };
        this.load(cx);
        this
    }

    fn release(&mut self, cx: &mut App) {
        if let Some(mut shown) = self.shown.take() {
            shown.looks.iter_mut().for_each(|l| l.icons.release(cx));
        }
    }

    fn save(&self) -> Option<(&Save, &Look)> {
        let shown = self.shown.as_ref()?;
        let name = self.selected.as_ref()?;
        let i = shown.looks.iter().position(|l| l.name == *name)?;
        Some((shown.card.contents.saves.get(i)?, &shown.looks[i]))
    }

    /// The saves the filter leaves, by their place on the card.
    fn listed(&self, cx: &App) -> Vec<usize> {
        let query = self.query.read(cx).value().trim().to_lowercase();
        let looks = self.shown.iter().flat_map(|s| s.looks.iter().enumerate());
        looks
            .filter(|(_, l)| l.matches(&query))
            .map(|(i, _)| i)
            .collect()
    }

    fn select(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        if self.selected != name {
            self.which = 0;
        }
        self.selected = name;
        self.show_icon(cx);
        cx.notify();
    }

    fn show_icon(&mut self, cx: &mut Context<Self>) {
        let icons = self.save().map(|(_, l)| l.icons.clone());
        let which = self.which;
        self.stage
            .update(cx, |s, cx| s.show(icons.as_ref(), which, cx));
    }

    fn put(&mut self, shown: Shown, cx: &mut Context<Self>) {
        self.release(cx);
        let has = |n: &String| shown.looks.iter().any(|l| l.name == *n);
        let selected = self
            .selected
            .take()
            .filter(has)
            .or_else(|| shown.looks.first().map(|l| l.name.clone()));
        self.shown = Some(shown);
        self.select(selected, cx);
    }

    /// Reads the card.
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone().filter(|_| self.busy.is_none()) else {
            return;
        };
        self.busy = Some(READING);
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            files::open(&path)
                .map(look)
                .map_err(|e| (e, files::can_format(&path)))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                this.unformatted = false;
                match result {
                    Ok(shown) => this.put(shown, cx),
                    Err((e, unformatted)) => {
                        this.release(cx);
                        this.select(None, cx);
                        this.unformatted = unformatted;
                        this.message = Some((e, !unformatted));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.message = None;
        self.load(cx);
    }

    fn pick(folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: !folder,
                directories: folder,
                multiple: false,
                prompt: Some("Open PS2 Memory Card".into()),
            },
        );
        cx.spawn_in(window, async move |_, cx| {
            if let Ok(Ok(Some(paths))) = answer.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = cx.update(|window, cx| show(Some(&path), window, cx));
            }
        })
        .detach();
    }

    /// Runs `work` on a background thread once the emulator says it does not have the card, then `then` with what
    /// came of it.
    fn write<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = self.path.clone().filter(|_| self.busy.is_none()) else {
            return;
        };
        self.busy = Some(WRITING);
        self.message = None;
        cx.notify();
        let connection = target::connection(cx).filter(|_| target::is_connected(cx));
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let slots = match connection {
                None => Ok(Vec::new()),
                Some(c) => {
                    let asked = cdp::run(async move {
                        c.storage_client().list(pb::ListStorageRequest {}).await
                    });
                    match asked.await {
                        Ok(Ok(reply)) => Ok(reply.into_inner().slots),
                        // An emulator without storage has no card in it.
                        Ok(Err(s)) if s.code() == tonic::Code::Unimplemented => Ok(Vec::new()),
                        Ok(Err(s)) => Err(cdp::describe(&s)),
                        Err(e) => Err(e),
                    }
                }
            };
            let result = match slots {
                Err(e) => Err(format!(
                    "The emulator did not say which cards are in it, so the card was not changed: {e}"
                )),
                Ok(slots) => {
                    executor
                        .spawn(async move {
                            match slot_with(&slots, &path, same_file) {
                                Some(slot) => Err(format!(
                                    "The card is in {slot} of the running emulator, which would write over the change. Eject it first."
                                )),
                                None => Ok(work()),
                            }
                        })
                        .await
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(t) => then(this, t, cx),
                    Err(e) => this.message = Some((e, true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Makes changes one after the other; each is a whole one, so that one that fails leaves the rest.
    fn change(
        &mut self,
        changes: Vec<(String, Change)>,
        mut failed: Vec<String>,
        verb: &'static str,
        cx: &mut Context<Self>,
    ) {
        let Some(card) = self.shown.as_ref().map(|s| s.card.clone()) else {
            return;
        };
        let backup = self.backup.clone();
        let select = changes.iter().rev().find_map(|(_, c)| match c {
            Change::Add { save, .. } => Some(save.name()),
            Change::Delete(_) => None,
        });
        self.write(
            move || {
                let (mut card, mut backup, mut done) = (card, backup, Vec::new());
                for (label, change) in changes {
                    match files::change(&card, &change, backup.clone()) {
                        Ok((new, kept)) => {
                            card = new;
                            backup = Some(kept);
                            done.push(label);
                        }
                        Err(e) => failed.push(format!("{label}: {e}")),
                    }
                }
                Changed {
                    shown: look(card),
                    backup,
                    done,
                    failed,
                }
            },
            move |this, changed, cx| {
                if let Some(select) = select.filter(|_| !changed.done.is_empty()) {
                    this.selected = Some(select);
                }
                this.put(changed.shown, cx);
                let mut text = Vec::new();
                if !changed.done.is_empty() {
                    let kept = changed.backup.as_deref().and_then(Path::file_name);
                    text.push(format!(
                        "{verb} {}. The card as it was before is beside it: {}",
                        changed.done.join(", "),
                        kept.unwrap_or_default().to_string_lossy()
                    ));
                }
                let error = !changed.failed.is_empty();
                text.extend(changed.failed);
                this.backup = changed.backup;
                this.message = Some((text.join("\n"), error));
            },
            cx,
        );
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((_, look)) = self.save() else {
            return;
        };
        let name = look.name.clone();
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Delete {} from this card?", look.called()),
            Some(&format!(
                "{name}\nA copy of the card is kept beside it before its first change."
            )),
            &["Delete", "Cancel"],
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    let change = (name.clone(), Change::Delete(name));
                    this.change(vec![change], Vec::new(), "Deleted", cx)
                });
            }
        })
        .detach();
    }

    fn pick_import(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: !folder,
                directories: folder,
                multiple: !folder,
                prompt: Some(
                    if folder {
                        "Import a Folder with a Save's Files"
                    } else {
                        "Import PS2 Saves"
                    }
                    .into(),
                ),
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = answer.await {
                let _ = this.update_in(cx, |this, window, cx| this.import(paths, window, cx));
            }
        })
        .detach();
    }

    /// Puts save files and folders of files on the card, asking before one replaces a save that is there.
    fn import(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || !self.changeable(cx) || paths.is_empty() {
            return;
        }
        let read = cx.background_executor().spawn(async move {
            paths
                .into_iter()
                .map(|p| {
                    let label = p.file_name().unwrap_or_default().to_string_lossy();
                    (label.into_owned(), read_source(&p))
                })
                .collect::<Vec<_>>()
        });
        cx.spawn_in(window, async move |this, cx| {
            let (mut changes, mut failed) = (Vec::<(String, Change)>::new(), Vec::new());
            for (label, save) in read.await {
                let save = match save {
                    Ok(save) => save,
                    Err(e) => {
                        failed.push(format!("{label}: {e}"));
                        continue;
                    }
                };
                let name = save.name();
                let added = changes.iter().any(|c| c.0.eq_ignore_ascii_case(&name));
                let Ok(ask) = this.update_in(cx, |this, window, cx| {
                    let there = this.shown.as_ref().is_some_and(|s| {
                        s.card.contents.saves.iter().any(|s| s.is_called(&name))
                    });
                    (there || added).then(|| {
                        dialogs::prompt(
                            window,
                            cx,
                            PromptLevel::Warning,
                            &format!("{name} is already on this card. Replace it?"),
                            Some(&format!(
                                "With {label}. A copy of the card is kept beside it before its first change."
                            )),
                            &["Replace", "Cancel"],
                        )
                    })
                }) else {
                    return;
                };
                let replace = ask.is_some();
                if let Some(ask) = ask
                    && ask.await != Ok(0)
                {
                    continue;
                }
                let save = Box::new(save);
                changes.push((name, Change::Add { save, replace }));
            }
            let _ = this.update(cx, |this, cx| {
                if !changes.is_empty() {
                    this.change(changes, failed, "Imported", cx);
                } else if !failed.is_empty() {
                    this.message = Some((failed.join("\n"), true));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn format(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            "Format this memory card?",
            Some("It has nothing on it yet. The empty file is kept beside it."),
            &["Format", "Cancel"],
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                this.write(
                    move || files::format(&path).map(|(card, backup)| (look(card), backup)),
                    |this, result, cx| match result {
                        Ok((shown, backup)) => {
                            this.unformatted = false;
                            this.backup = Some(backup);
                            this.put(shown, cx);
                            this.message = Some(("The card is formatted.".into(), false));
                        }
                        Err(e) => this.message = Some((e, true)),
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    /// Asks where, and writes `bytes` there; `short` when they are not all of the file.
    fn export(
        &mut self,
        suggested: String,
        bytes: Vec<u8>,
        short: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let folder = storage::get_string(FOLDER_KEY)
            .map(PathBuf::from)
            .or_else(|| Some(self.path.as_ref()?.parent()?.to_owned()))
            .unwrap_or_default();
        let card = self.path.clone();
        let answer = dialogs::prompt_for_new_path(cx, &folder, Some(&host_name(&suggested)));
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = answer.await else {
                return;
            };
            let result = executor
                .spawn(async move {
                    // Nothing goes over the card itself, or into a folder card.
                    if card.is_some_and(|c| path.ancestors().any(|p| same_file(p, &c))) {
                        return Err("Choose a place outside the memory card.".to_owned());
                    }
                    safe_file::write(&path, &bytes)
                        .map(|()| path.clone())
                        .map_err(|e| format!("{} could not be written: {e}", path.display()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.message = Some(match (result, short) {
                    (Ok(path), short) => {
                        if let Some(folder) = path.parent() {
                            storage::set(FOLDER_KEY, folder.to_string_lossy().into_owned());
                        }
                        let text = format!("Exported {suggested} to {}", path.display());
                        match short {
                            Some(short) => (format!("{text}, but {short}"), true),
                            None => (text, false),
                        }
                    }
                    (Err(e), _) => (e, true),
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn export_save(&mut self, cx: &mut Context<Self>) {
        let Some((save, _)) = self.save() else {
            return;
        };
        match memory_card::write_psu(save) {
            Ok(psu) => {
                let name = format!("{}.psu", save.name());
                self.export(name, psu, None, cx)
            }
            Err(e) => {
                let e = format!("{e} Its files can still be exported one by one.");
                self.message = Some((e, true));
                cx.notify();
            }
        }
    }

    fn export_file(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(f) = self
            .save()
            .and_then(|(s, _)| s.files.iter().find(|f| f.name == name))
        else {
            return;
        };
        let short = (f.data.len() < f.size)
            .then(|| format!("only {} of its {} bytes read.", f.data.len(), f.size));
        let own = f.name.rsplit('/').next().unwrap_or_default().to_owned();
        let data = f.data.clone();
        self.export(own, data, short, cx)
    }

    // ── In a running emulator ────────────────────────────────────────────────

    /// The emulator's slot the card is in: its id and name.
    fn slot(&self, cx: &App) -> Option<(String, String)> {
        let name = slot_with(known_slots(cx), self.path.as_ref()?, same_text)?;
        let slot = known_slots(cx).iter().find(|s| s.name == name)?;
        Some((slot.id.clone(), name))
    }

    fn changeable(&self, cx: &App) -> bool {
        self.slot(cx).is_none()
            && self
                .shown
                .as_ref()
                .is_some_and(|s| s.card.contents.problems.is_empty())
    }

    /// Has the emulator write the card to its file, and take it out when `eject`; then reads it again.
    fn save_in_emulator(&mut self, slot: String, eject: bool, cx: &mut Context<Self>) {
        let Some(c) = target::connection(cx).filter(|_| self.busy.is_none()) else {
            return;
        };
        self.busy = Some(if eject { "Ejecting…" } else { "Saving…" });
        self.message = None;
        cx.notify();
        let asked = cdp::run(async move {
            let mut storage = c.storage_client();
            if eject {
                let request = pb::EjectStorageRequest { slot };
                storage.eject(request).await.map(|_| ())
            } else {
                storage
                    .flush(pb::FlushStorageRequest { slot })
                    .await
                    .map(|_| ())
            }
        });
        cx.spawn(async move |this, cx| {
            let result = asked.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(s)) => this.message = Some((cdp::describe(&s), true)),
                    Err(e) => this.message = Some((e, true)),
                }
                target::refresh_description(cx);
                this.load(cx);
                cx.notify();
            });
        })
        .detach();
    }

    // ── What it shows ────────────────────────────────────────────────────────

    fn head(&self, changeable: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let idle = self.busy.is_none();
        let can = idle && changeable;
        let name = self
            .path
            .as_deref()
            .and_then(Path::file_name)
            .unwrap_or_default();
        let about = match &self.shown {
            Some(s) => {
                let c = &s.card.contents;
                [
                    "PS2 memory card".to_owned(),
                    plural(c.saves.len(), "save"),
                    format!("{} used", size(c.room - c.free)),
                    format!("{} free", size(c.free)),
                    s.card.about(),
                ]
                .join(" · ")
            }
            None => "PS2 memory card".into(),
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(page::TITLE))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(name.to_string_lossy().into_owned()),
            )
            .child(page::muted(self.busy.map_or(about, str::to_owned)).min_w_0().truncate())
            .child(div().flex_1())
            .when(self.shown.is_some(), |d| {
                d.child(
                    page::tool("mc-import", icons::ADD, Some("Import Save…".into()), can, true)
                        .flex_none()
                        .tooltip(|w, cx| {
                            Tooltip::new("Save files: .psu, .max (Action Replay Max), .cbs (CodeBreaker), .sps and .xps (SharkPort, X-Port), .psv (PS3). They can be dropped on this page too, and folders")
                                .build(w, cx)
                        })
                        .when(can, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| {
                                this.pick_import(false, window, cx)
                            }))
                        }),
                )
                .child(
                    page::tool(
                        "mc-import-folder",
                        icons::FOLDER,
                        Some("Import Folder…".into()),
                        can,
                        false,
                    )
                    .flex_none()
                    .tooltip(|w, cx| {
                        Tooltip::new("A folder with one save's files (icon.sys and the rest)")
                            .build(w, cx)
                    })
                    .when(can, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| {
                            this.pick_import(true, window, cx)
                        }))
                    }),
                )
            })
            .child(
                page::tool("mc-reload", icons::REFRESH, Some("Reload".into()), idle, false)
                    .flex_none()
                    .when(idle, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.reload(cx)))
                    }),
            )
    }

    fn save_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        struct Row {
            name: String,
            called: String,
            titled: bool,
            taken: String,
            date: String,
            icons: SaveIcons,
        }
        let shown = self.shown.as_ref();
        let rows: Vec<Row> = self
            .listed(cx)
            .into_iter()
            .filter_map(|i| {
                let s = shown?;
                let (save, look) = (&s.card.contents.saves[i], &s.looks[i]);
                Some(Row {
                    name: look.name.clone(),
                    called: look.called().to_owned(),
                    titled: look.title.is_some(),
                    taken: size(save.taken),
                    date: day(save.entry.modified()),
                    icons: look.icons.clone(),
                })
            })
            .collect();
        let none = rows.is_empty();
        let weak = cx.entity().downgrade();
        let selected = self.selected.clone();
        let list = uniform_list("mc-saves", rows.len(), move |range, _, _| {
            range
                .map(|i| {
                    let r = &rows[i];
                    let on = selected.as_ref() == Some(&r.name);
                    let (weak, name) = (weak.clone(), r.name.clone());
                    list_row(
                        ("mc-save", i),
                        on,
                        save_icon_view::small(Some(&r.icons), icons::SAVE),
                        &r.called,
                        r.titled.then_some(&r.name[..]),
                        [r.taken.clone(), r.date.clone()],
                    )
                    .on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.focus.focus(window, cx);
                            this.select(Some(name.clone()), cx)
                        });
                    })
                })
                .collect()
        })
        .track_scroll(&self.list)
        .flex_1();
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(Input::new(&self.query).small().cleanable(true))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme::widget_border())
                    .map(|d| {
                        if none {
                            d.child(page::muted("No saves match.").px(px(12.)).py(px(8.)))
                        } else {
                            d.child(list)
                        }
                    }),
            )
    }

    fn preview(&self, changeable: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some((save, look)) = self.save() else {
            return div().w(px(PREVIEW)).flex_none().into_any_element();
        };
        let idle = self.busy.is_none();
        let can = idle && changeable;
        let variants = look.icons.variants();
        let files = save.files.iter().enumerate().map(|(i, f)| {
            let own = f.name.clone();
            file_row(
                ("mc-file", i),
                f,
                cx.listener(move |this, _, _, cx| this.export_file(&own, cx)),
            )
        });
        div()
            .id("mc-preview")
            .w(px(PREVIEW))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().size(px(STAGE)).flex_none().child(self.stage.clone()))
            .when(variants.len() > 1, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .children(variants.into_iter().map(|v| {
                            variant(["List", "Copy", "Delete"][v], v == self.which).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.which = v;
                                    this.show_icon(cx);
                                    cx.notify();
                                }),
                            )
                        })),
                )
            })
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(look.called().to_owned()),
            )
            .child(page::muted(look.name.clone()).text_size(px(12.)))
            .child(details([
                ("Size", size(save.taken)),
                ("Created", moment(save.entry.created())),
                ("Modified", moment(save.entry.modified())),
            ]))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        page::tool(
                            "mc-export",
                            icons::SAVE,
                            Some("Export…".into()),
                            idle,
                            false,
                        )
                        .tooltip(|w, cx| {
                            Tooltip::new(
                                "The whole save in one .psu file, for other cards and tools",
                            )
                            .build(w, cx)
                        })
                        .when(idle, |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.export_save(cx)))
                        }),
                    )
                    .child(
                        page::tool("mc-delete", icons::TRASH, Some("Delete".into()), can, false)
                            .when(can, |d| {
                                d.on_click(
                                    cx.listener(|this, _, window, cx| this.delete(window, cx)),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .mt(px(6.))
                    .px(px(6.))
                    .py(px(3.))
                    .text_size(px(12.))
                    .border_b_1()
                    .border_color(theme::widget_border())
                    .child(page::muted("File").flex_1())
                    .child(page::muted("Bytes").mr(px(26.))),
            )
            .children(files)
            .into_any_element()
    }

    /// Why the card cannot be changed when that is so, and what is worth knowing about it.
    fn notices(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some((id, name)) = self.slot(cx) {
            let again = id.clone();
            out.push(
                notice(false, format!(
                    "In {name} of the running emulator. This is the card as last saved. Eject it to change it here: \
                     the emulator writes its own copy over the file. Console Setup puts it back."
                ))
                .child(link("mc-flush", "Save Now and Reload").on_click(cx.listener(
                    move |this, _, _, cx| this.save_in_emulator(id.clone(), false, cx),
                )))
                .child(link("mc-eject", "Eject").on_click(cx.listener(
                    move |this, _, _, cx| this.save_in_emulator(again.clone(), true, cx),
                )))
                .child(link("mc-setup", "Console Setup").on_click(|_, window, cx| {
                    setup::request_tab(cx, setup::Tab::Storage);
                    commands::execute(setup::SETUP, window, cx)
                }))
                .into_any_element(),
            );
        }
        let Some(c) = self.shown.as_ref().map(|s| &s.card.contents) else {
            return out;
        };
        if !c.problems.is_empty() {
            let first = c.problems.iter().take(3).cloned().collect::<Vec<_>>();
            let more = match c.problems.len().saturating_sub(3) {
                0 => String::new(),
                n => format!(" And {n} more."),
            };
            out.push(
                notice(true, format!(
                    "This card is damaged. It is shown as far as it reads, and Studio does not write to it. {}{more}",
                    first.join(" ")
                ))
                .into_any_element(),
            );
        }
        out.extend(
            c.notes
                .iter()
                .map(|n| notice(false, n.clone()).into_any_element()),
        );
        out
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // The keys are the filter's while it has them.
        if !self.focus.is_focused(window) {
            return;
        }
        let step = match event.keystroke.key.as_str() {
            "down" => 1,
            "up" => -1,
            _ => return,
        };
        let listed = self.listed(cx);
        let Some(shown) = &self.shown else { return };
        let at = listed
            .iter()
            .position(|i| Some(&shown.looks[*i].name) == self.selected.as_ref());
        let next = at.map_or(0, |at| (at as isize + step).max(0) as usize);
        if let Some(i) = listed.get(next) {
            let name = shown.looks[*i].name.clone();
            self.list.scroll_to_item(next, ScrollStrategy::Nearest);
            self.select(Some(name), cx);
            cx.stop_propagation();
        }
    }

    /// The page without a card: it asks for one.
    fn ask(&self, cx: &mut Context<Self>) -> AnyElement {
        let slots = inserted(cx, pb::StorageKind::MemoryCard);
        let actions = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(
                parts::primary_button("mc-open", "Open Card…")
                    .cursor_pointer()
                    .on_click(cx.listener(|_, _, window, cx| Self::pick(false, window, cx))),
            )
            .child(
                link("mc-open-folder", "Open Folder Card…")
                    .on_click(cx.listener(|_, _, window, cx| Self::pick(true, window, cx))),
            )
            .children(slots.into_iter().enumerate().map(|(i, (slot, path))| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                link(format!("mc-slot-{i}"), format!("{slot}: {name}"))
                    .on_click(move |_, window, cx| show(Some(&path), window, cx))
            }))
            .into_any_element();
        page::empty(
            icons::SAVE,
            "The saves on a PS2 memory card: see their files, export them, import others, delete. A card also opens \
             from the Explorer. Console Setup makes new ones.",
            Some(actions),
        )
    }
}

/// The preview beside the list, and the picture on top of it.
const PREVIEW: f32 = 340.;
const STAGE: f32 = 260.;

/// A date and time where the user is.
pub(super) fn moment(t: memory_card::Time) -> String {
    if t.is_set() {
        t.local().to_string()
    } else {
        "—".into()
    }
}

fn day(t: memory_card::Time) -> String {
    let text = moment(t);
    text.split(' ').next().unwrap_or_default().replace('—', "")
}

/// A row of the lists: an icon, a title over its folder's name, and two lines at the right.
pub(super) fn list_row(
    id: impl Into<gpui_kit::ElementId>,
    selected: bool,
    icon: impl IntoElement,
    title: &str,
    under: Option<&str>,
    right: [String; 2],
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id.into())
        .w_full()
        .h(px(57.))
        .flex()
        .items_center()
        .gap(px(10.))
        .pl(px(4.))
        .pr(px(10.))
        .cursor_pointer()
        .border_b_1()
        .border_color(theme::widget_border())
        .when(selected, |d| d.bg(theme::list_active_selection()))
        .when(!selected, |d| d.hover(|s| s.bg(theme::list_hover())))
        .child(icon)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(title.to_owned()),
                )
                .children(under.map(|u| page::muted(u.to_owned()).truncate().text_size(px(12.)))),
        )
        .child(
            div()
                .flex_none()
                .text_right()
                .text_size(px(12.))
                .children(right.into_iter().filter(|r| !r.is_empty()).map(page::muted)),
        )
}

/// Names and values under each other.
pub(super) fn details<const N: usize>(rows: [(&'static str, String); N]) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(2.))
        .text_size(px(12.))
        .children(rows.into_iter().map(|(name, value)| {
            div()
                .flex()
                .child(page::muted(name).w(px(70.)).flex_none())
                .child(div().min_w_0().child(value))
        }))
}

/// One of a save's icons to look at.
pub(super) fn variant(label: &'static str, active: bool) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(label)
        .px(px(8.))
        .py(px(2.))
        .rounded(px(3.))
        .border_1()
        .border_color(if active {
            theme::focus_border()
        } else {
            gpui_kit::transparent_black().into()
        })
        .text_size(px(12.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::toolbar_hover()))
        .child(label)
}

pub(super) fn link(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id.into())
        .flex_none()
        .text_color(theme::text_link())
        .cursor_pointer()
        .hover(|s| s.underline())
        .child(label.into())
}

pub(super) fn notice(warning: bool, text: String) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_start()
        .gap(px(8.))
        .child(
            icon(if warning { icons::WARNING } else { icons::INFO }, px(14.))
                .mt(px(2.))
                .flex_none()
                .when(warning, |i| i.text_color(rgb(WARNING))),
        )
        .child(div().flex_1().min_w_0().child(text))
}

/// How full something is.
pub(super) fn bar(part: f32) -> impl IntoElement {
    div()
        .h(px(4.))
        .flex_none()
        .rounded(px(2.))
        .bg(theme::widget_border())
        .child(
            div()
                .h_full()
                .rounded(px(2.))
                .w(relative(part.clamp(0., 1.)))
                .bg(theme::button_bg()),
        )
}

/// A page's own frame.
pub(super) fn frame() -> gpui_kit::Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .gap(px(10.))
        .px(px(24.))
        .pt(px(20.))
        .pb(px(16.))
        .overflow_hidden()
        .bg(theme::editor_bg())
        .text_size(px(13.))
        .text_color(theme::foreground())
}

fn file_row(
    id: impl Into<gpui_kit::ElementId>,
    f: &SaveFile,
    export: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let button = format!("mc-export-{}", f.name);
    div()
        .id(id.into())
        .h(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(6.))
        .text_size(px(12.))
        .rounded(px(3.))
        .hover(|s| s.bg(theme::list_hover()))
        .child(div().flex_1().min_w_0().truncate().child(f.name.clone()))
        .when(f.data.len() < f.size, |d| {
            d.child(
                div()
                    .flex_none()
                    .text_color(rgb(WARNING))
                    .child(format!("{} read", f.data.len())),
            )
        })
        .child(div().flex_none().child(f.size.to_string()))
        .child(
            parts::action_button(button, icons::SAVE)
                .tooltip(|w, cx| Tooltip::new("Export this file…").build(w, cx))
                .on_click(export),
        )
}

impl Focusable for MemoryCards {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MemoryCards {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let changeable = self.changeable(cx);
        let root = frame()
            .id("memory-cards")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
            );
        if self.path.is_none() {
            return root.child(self.ask(cx)).into_any_element();
        }
        let used = self.shown.as_ref().map(|s| {
            let c = &s.card.contents;
            1. - c.free as f32 / c.room.max(1) as f32
        });
        let empty = self.shown.as_ref().is_some_and(|s| s.looks.is_empty());
        root.when(changeable, |d| {
            d.drag_over::<ExternalPaths>(|s, _, _, _| s.bg(theme::editor_group_drop_bg()))
                .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                    this.import(paths.paths().to_vec(), window, cx)
                }))
        })
        .child(self.head(changeable, cx))
        .children(used.map(bar))
        .children(self.notices(cx))
        .when_some(self.message.clone(), |d, (text, error)| {
            d.child(message(text, error))
        })
        .when(self.unformatted, |d| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        parts::primary_button("mc-format", "Format")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| this.format(window, cx))),
                    )
                    .child(page::muted(
                        "or let the game or the PS2's browser format it.",
                    )),
            )
        })
        .map(|d| {
            if empty {
                d.child(page::muted("No saves on this card."))
            } else if self.shown.is_some() {
                d.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .gap(px(16.))
                        .child(self.save_list(cx))
                        .child(self.preview(changeable, cx)),
                )
            } else {
                d
            }
        })
        .into_any_element()
    }
}

/// What was done, or why not.
pub(super) fn message(text: impl Into<SharedString>, error: bool) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(10.))
        .py(px(6.))
        .rounded(px(3.))
        .border_1()
        .border_color(theme::widget_border())
        .when(error, |d| d.text_color(rgb(ERROR)))
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_a_card_that_is_in_a_slot() {
        let slot = |name: &str, path: Option<&str>| pb::StorageSlot {
            name: name.into(),
            current: path.map(|p| pb::StorageMedium {
                path: p.into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let slots = [
            slot("Slot 1", None),
            slot("Slot 2", Some("")),
            slot("Slot 3", Some("C:/Cards/Card.ps2")),
        ];
        let find = |p: &str| slot_with(&slots, Path::new(p), same_text);
        assert_eq!(find("c:\\cards\\card.PS2").as_deref(), Some("Slot 3"));
        assert_eq!(find("C:\\Cards\\Other.ps2"), None);
        assert_eq!(find(""), None);
    }

    #[test]
    fn one_file_by_two_paths_is_the_same() {
        let dir = std::env::temp_dir();
        assert!(same_file(&dir, &dir.join(".")));
        assert!(!same_file(&dir, &dir.join("no such card.ps2")));
    }

    #[test]
    fn sizes_read_as_in_the_pack() {
        assert_eq!(size(0), "0 KB");
        assert_eq!(size(1), "1 KB");
        assert_eq!(size(73 * 1024), "73 KB");
        assert_eq!(size(8 << 20), "8 MB");
        assert_eq!(size(8000 * 1024), "7.81 MB");
    }

    #[test]
    fn a_save_is_found_by_its_title_and_its_folder() {
        let save = memory_card::sample_save("BASLUS-20312", "Dark Hero", &[("DATA", 10)]);
        let look = Look::of(&save);
        assert_eq!(look.called(), "Dark Hero");
        for (query, found) in [("", true), ("hero", true), ("20312", true), ("x", false)] {
            assert_eq!(look.matches(query), found, "{query}");
        }
        // It names no model: the list has a plain icon, and the stage says why.
        assert!(look.icons.small.is_none() && look.icons.problem.is_some());
    }

    #[test]
    fn a_dropped_folder_is_a_save() {
        let dir = std::env::temp_dir().join(format!("cds-drop-{}", std::process::id()));
        let own = dir.join("BESLES-1SAVE");
        std::fs::create_dir_all(own.join("inside")).unwrap();
        std::fs::write(own.join("b"), [1; 5]).unwrap();
        std::fs::write(own.join("a"), [2; 3]).unwrap();
        let save = read_source(&own).unwrap();
        assert_eq!(save.name(), "BESLES-1SAVE");
        let names: Vec<_> = save.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
        assert!(
            read_source(&own.join("b"))
                .unwrap_err()
                .contains("not a PS2 save")
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
