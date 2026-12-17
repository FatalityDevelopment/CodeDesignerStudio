//! The Cheat Archive (`web/src/contrib/console/cheatArchive.tsx`): folders of old cheat text files (the
//! CheatCodeArchive's databases, anyone's .txt collections), browsed as a library rather than one game's lists.
//! Each folder's subfolders are its databases (MEMORY-PS2-CODEBREAKER, MEMORY-PS2-GSHI-DB…); every file is a game,
//! named and matched to its cover by the serial in its name or header. A file opens as its folders of cheats
//! (credits, codes) to pick from (Add to Cheat List puts them in the running game's cheat list, Copy copies their
//! codes) or as text to edit and save in its own format.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

use gpui_kit::{
    AnyElement, App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        Sizable,
        button::Button,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba, uniform_list,
};
use serde_json::{Value, json};

use super::{
    cheat_archive_model::{self as model, ArchiveDoc},
    cheats,
    game_art::{self, Game, normalize_serial},
    run_info, target,
};
use crate::{
    base::icons::{self, Glyph, icon},
    platform::{commands, configuration, contributions::EditorInput, dialogs, output},
    theme,
    workbench::{self, quick_input},
};

pub const CHEAT_ARCHIVE: &str = "console.cheatArchive";
pub const ARCHIVE_SETTING: &str = "cheats.archiveFolders";
const EXTENSIONS: [&str; 5] = ["txt", "cht", "cmp", "cb", "pnach"];

/// A search the next archive opened starts with (Game Compatibility's Cheats in the Archive).
#[derive(Default)]
struct Search(Option<String>);
impl gpui_kit::Global for Search {}

/// Opens the archive, searching for `search` (a serial or title) when given.
pub fn show(search: Option<String>, window: &mut Window, cx: &mut App) {
    if let Some(s) = search {
        cx.set_global(Search(Some(s)));
    }
    workbench::editors::open_editor(
        EditorInput {
            type_id: CHEAT_ARCHIVE,
            resource: "console-cheat-archive".into(),
            title: "Cheat Archive".into(),
            icon: icons::LIBRARY,
            description: None,
        },
        true,
        window,
        cx,
    );
}

#[derive(Clone, Debug, PartialEq)]
struct ArchiveFile {
    path: PathBuf,
    name: String,
    /// The subfolder it is in ("MEMORY-PS2-CODEBREAKER"), or the folder's own name.
    database: String,
    title: String,
    /// Normalized serial, when the name has one.
    serial: Option<String>,
}

fn folders(cx: &App) -> Vec<String> {
    configuration::get(cx, ARCHIVE_SETTING)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .filter(|f| !f.trim().is_empty())
        .collect()
}

fn index_folder(folder: &Path) -> Vec<ArchiveFile> {
    let mut out = Vec::new();
    let name_of = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let add = |out: &mut Vec<ArchiveFile>, path: PathBuf, database: &str| {
        let name = name_of(&path);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase);
        if !path.is_file()
            || !ext.is_some_and(|e| EXTENSIONS.contains(&e.as_str()))
            || name.eq_ignore_ascii_case("DBCFG.txt")
        {
            return;
        }
        let (title, serial) = model::describe_file(&name);
        out.push(ArchiveFile {
            serial: serial
                .map(|s| normalize_serial(&s))
                .or_else(|| model::serial_in(&name)),
            path,
            name,
            database: database.to_owned(),
            title,
        });
    };
    let Ok(top) = std::fs::read_dir(folder) else {
        return out;
    };
    let own = name_of(folder);
    for e in top.flatten() {
        let p = e.path();
        if p.is_dir() {
            // One level of databases below (the CheatCodeArchive's Database folder holds one per cheat device).
            let db = name_of(&p);
            for f in std::fs::read_dir(&p).into_iter().flatten().flatten() {
                add(&mut out, f.path(), &db);
            }
        } else {
            add(&mut out, p, &own);
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Cheats,
    Text,
}

pub struct CheatArchive {
    focus: FocusHandle,
    files: Option<Vec<ArchiveFile>>,
    indexed_for: Vec<String>,
    database: String,
    query: Entity<InputState>,
    selected: Option<PathBuf>,
    open_path: Option<PathBuf>,
    doc: Option<ArchiveDoc>,
    text: Entity<TextareaState>,
    saved_text: String,
    mode: Mode,
    picked: HashSet<(usize, usize)>,
    collapsed: HashSet<usize>,
    loading: bool,
    _subscriptions: Vec<Subscription>,
}

impl CheatArchive {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search games and serials"));
        if let Some(s) = cx.try_global::<Search>().and_then(|s| s.0.clone()) {
            query.update(cx, |q, cx| q.set_value(s, window, cx));
            cx.set_global(Search(None));
        }
        let text = cx.new(|cx| TextareaState::new(window, cx).auto_grow(20, 400));
        let subs = vec![
            cx.subscribe(&query, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&text, |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) && !this.loading {
                    cx.notify();
                }
            }),
        ];
        let mut this = Self {
            focus: cx.focus_handle(),
            files: None,
            indexed_for: Vec::new(),
            database: String::new(),
            query,
            selected: None,
            open_path: None,
            doc: None,
            text,
            saved_text: String::new(),
            mode: Mode::Cheats,
            picked: HashSet::new(),
            collapsed: HashSet::new(),
            loading: false,
            _subscriptions: subs,
        };
        this.reindex(cx);
        this
    }

    /// Reads the folders again (off the UI thread).
    fn reindex(&mut self, cx: &mut Context<Self>) {
        let list = folders(cx);
        self.indexed_for = list.clone();
        self.files = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let mut all: Vec<ArchiveFile> = list
                .iter()
                .flat_map(|f| index_folder(Path::new(f)))
                .collect();
            all.sort_by(|a, b| {
                a.title
                    .to_lowercase()
                    .cmp(&b.title.to_lowercase())
                    .then_with(|| a.database.cmp(&b.database))
            });
            all
        });
        cx.spawn(async move |this, cx| {
            let all = task.await;
            let _ = this.update(cx, |this, cx| {
                this.files = Some(all);
                cx.notify();
            });
        })
        .detach();
    }

    fn shown(&self, cx: &App) -> Vec<ArchiveFile> {
        let q = self.query.read(cx).value().trim().to_lowercase();
        let q_serial = normalize_serial(&q).to_lowercase();
        self.files
            .iter()
            .flatten()
            .filter(|f| {
                (self.database.is_empty() || f.database == self.database)
                    && (q.is_empty()
                        || f.title.to_lowercase().contains(&q)
                        || f.name.to_lowercase().contains(&q)
                        || f.serial
                            .as_deref()
                            .is_some_and(|s| s.to_lowercase() == q_serial))
            })
            .cloned()
            .collect()
    }

    /// Reads the file shown into the cheats and the text.
    fn open(&mut self, file: Option<&ArchiveFile>, window: &mut Window, cx: &mut Context<Self>) {
        self.picked.clear();
        self.collapsed.clear();
        self.open_path = file.map(|f| f.path.clone());
        let Some(file) = file else {
            self.doc = None;
            return;
        };
        match std::fs::read(&file.path) {
            Ok(bytes) => {
                let body = String::from_utf8_lossy(&bytes).replace("\r\n", "\n");
                self.doc = Some(model::parse_archive(&body));
                self.saved_text = body.clone();
                self.loading = true;
                self.text.update(cx, |s, cx| s.set_value(body, window, cx));
                self.loading = false;
            }
            Err(e) => {
                output::log(cx, format!("[error] {}: {e}", file.name));
                self.doc = None;
            }
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.text.read(cx).value() != self.saved_text.as_str()
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.open_path.clone() else {
            return;
        };
        let text = self.text.read(cx).value().to_string();
        match std::fs::write(&path, &text) {
            Ok(()) => {
                self.doc = Some(model::parse_archive(&text));
                self.saved_text = text;
                output::log(cx, format!("Saved {}.", path.display()));
            }
            Err(e) => output::log(cx, format!("[error] Saving {}: {e}", path.display())),
        }
        cx.notify();
    }

    fn add_folder(&mut self, cx: &mut Context<Self>) {
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(
                    "A folder of cheat text files (or the CheatCodeArchive's Database folder)"
                        .into(),
                ),
            },
        );
        cx.spawn(async move |_, cx| {
            if let Ok(Ok(Some(paths))) = answer.await
                && let Some(p) = paths.into_iter().next()
            {
                cx.update(|cx| {
                    let mut list = folders(cx);
                    let p = p.display().to_string();
                    if !list.contains(&p) {
                        list.push(p);
                        configuration::update(cx, ARCHIVE_SETTING, json!(list));
                    }
                });
            }
        })
        .detach();
    }

    fn new_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = folders(cx);
        let Some(target_folder) = list.first().cloned() else {
            self.add_folder(cx);
            return;
        };
        let where_ = if self.database.is_empty() {
            PathBuf::from(&target_folder)
        } else {
            let sub = Path::new(&target_folder).join(&self.database);
            if sub.is_dir() {
                sub
            } else {
                PathBuf::from(&target_folder)
            }
        };
        let running = target::description(cx)
            .filter(|_| target::is_connected(cx))
            .and_then(|d| d.game.as_ref())
            .map(|g| g.serial.clone())
            .filter(|s| !s.is_empty());
        let value = running
            .map(|s| {
                let title = game_art::known_game("ps2", &s)
                    .map(|g| g.title.clone())
                    .unwrap_or_else(|| "Game".into());
                format!("{title} - {s}")
            })
            .unwrap_or_default();
        let weak = cx.entity().downgrade();
        quick_input::prompt_with(
            "New cheat file: Game title - SLUS_123.45",
            value,
            move |title, window, cx| {
                let title = title.trim().to_owned();
                if title.is_empty() {
                    return;
                }
                let file: String = title
                    .chars()
                    .map(|c| if "<>:\"/\\|?*".contains(c) { '_' } else { c })
                    .collect();
                let path = where_.join(format!("{file}.CMP.txt"));
                if path.exists() {
                    output::log(cx, format!("[error] {} already exists.", path.display()));
                    return;
                }
                let serial = model::serial_in(&title).unwrap_or_default();
                let name = match title.rsplit_once(" - ") {
                    Some((t, s)) if model::serial_in(s).is_some() => t.to_owned(),
                    _ => title.clone(),
                };
                let header = format!("^2 = GameID: {serial}\n^3 = NAME: {name}\n");
                if let Err(e) = std::fs::write(&path, header) {
                    output::log(cx, format!("[error] {}: {e}", path.display()));
                    return;
                }
                let _ = window;
                let _ = weak.update(cx, |this, cx| {
                    this.selected = Some(path.clone());
                    this.mode = Mode::Text;
                    this.reindex(cx);
                });
            },
            window,
            cx,
        );
    }

    fn all_cheats(&self) -> Vec<((usize, usize), model::ArchiveCheat, String)> {
        self.doc
            .iter()
            .flat_map(|d| {
                d.folders.iter().enumerate().flat_map(|(fi, f)| {
                    f.cheats
                        .iter()
                        .enumerate()
                        .map(move |(ci, c)| ((fi, ci), c.clone(), f.name.clone()))
                })
            })
            .collect()
    }

    fn add_to_list(&mut self, cx: &mut Context<Self>) {
        let all = self.all_cheats();
        let chosen: Vec<_> = all
            .iter()
            .filter(|(k, ..)| self.picked.contains(k))
            .cloned()
            .collect();
        let list = if chosen.is_empty() { all } else { chosen };
        let count = list.len();
        let cheats_list = list
            .into_iter()
            .map(|(_, c, folder)| {
                let mut notes: Vec<String> = c.notes.clone();
                notes.extend(c.credits.iter().map(|cr| format!("Credit: {cr}")));
                cheats::Cheat {
                    name: c.name.clone(),
                    section: Some(folder).filter(|f| !f.is_empty()),
                    enabled: false,
                    source: c.codes.join("\n"),
                    notes: Some(notes.join("\n")).filter(|n| !n.is_empty()),
                }
            })
            .collect();
        cheats::add_cheats(cx, cheats_list);
        output::log(
            cx,
            format!("Added {count} cheats to the cheat list (off until you turn them on)."),
        );
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, cx| {
                commands::execute("console.cheatManager", window, cx)
            });
        }
    }
}

fn tool(
    id: impl Into<SharedString>,
    glyph: Glyph,
    label: impl Into<SharedString>,
    enabled: bool,
    active: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .py(px(2.))
        .rounded(px(3.))
        .when(active, |d| d.bg(rgba(0x0078d433)))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::toolbar_hover()))
        })
        .when(!enabled, |d| d.opacity(0.5))
        .child(icon(glyph, px(14.)))
        .child(label.into())
}

fn button(
    id: impl Into<SharedString>,
    glyph: Glyph,
    label: &'static str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(5.))
        .py(px(4.))
        .px(px(11.))
        .rounded(px(2.))
        .bg(rgb(0x3a3d41))
        .hover(|s| s.bg(rgb(0x45494e)))
        .cursor_pointer()
        .child(icon(glyph, px(14.)))
        .when(!label.is_empty(), |d| d.child(label))
}

fn badge(text: String, live: bool) -> impl IntoElement {
    div()
        .px(px(6.))
        .rounded(px(3.))
        .bg(if live { rgb(0x2ea043) } else { rgb(0x0e639c) })
        .text_color(rgb(0xffffff))
        .text_size(px(11.))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .line_height(px(16.))
        .child(text)
}

fn checkbox(checked: bool) -> impl IntoElement {
    div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .bg(theme::input_bg())
        .border_1()
        .border_color(theme::input_border())
        .when(checked, |d| d.child(icon(icons::CHECK, px(14.))))
}

impl Focusable for CheatArchive {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CheatArchive {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let list = folders(cx);
        if list != self.indexed_for {
            self.reindex(cx);
        }
        let page = div()
            .id("cheat-archive")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(18.))
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground());
        if list.is_empty() {
            return page
                .child(div().text_size(px(20.)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Cheat Archive"))
                .child("The Cheat Archive shows folders of cheat text files: the CheatCodeArchive's Database folder (its CodeBreaker, GameShark, Xploder and CMP databases), or your own .txt collections.")
                .child(
                    div().flex().child(
                        crate::workbench::parts::primary_button("ca-add-first", "Add Folder…")
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.add_folder(cx))),
                    ),
                )
                .into_any_element();
        }

        let shown = self.shown(cx);
        let current = self
            .selected
            .as_ref()
            .and_then(|p| self.files.iter().flatten().find(|f| &f.path == p))
            .or(shown.first())
            .cloned();
        if current.as_ref().map(|f| &f.path) != self.open_path.as_ref() {
            self.open(current.as_ref(), window, cx);
        }
        let mut databases: Vec<String> = self
            .files
            .iter()
            .flatten()
            .map(|f| f.database.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        databases.sort();
        let running = target::description(cx)
            .filter(|_| target::is_connected(cx))
            .cloned();
        let running_serial = running
            .as_ref()
            .and_then(|d| d.game.as_ref())
            .map(|g| g.serial.clone())
            .filter(|s| !s.is_empty());

        // The header.
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child("Cheat Archive"),
            )
            .child(
                div()
                    .text_color(theme::description_foreground())
                    .child(match &self.files {
                        Some(f) => format!(
                            "{} files in {} {}",
                            f.len(),
                            databases.len(),
                            if databases.len() == 1 {
                                "folder"
                            } else {
                                "folders"
                            }
                        ),
                        None => "Reading the folders…".into(),
                    }),
            )
            .child(div().flex_1());
        for (i, f) in list.iter().enumerate() {
            let f2 = f.clone();
            let short = Path::new(f)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| f.clone());
            let tip: SharedString = f.clone().into();
            header = header.child(
                div()
                    .id(("ca-folder", i))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .child(icon(icons::FOLDER, px(14.)))
                    .child(short)
                    .child(
                        div()
                            .id(("ca-folder-remove", i))
                            .cursor_pointer()
                            .rounded(px(3.))
                            .hover(|s| s.bg(theme::toolbar_hover()))
                            .child(icon(icons::CLOSE, px(12.)))
                            .tooltip(|w, cx| {
                                Tooltip::new("Remove from the archive (the files stay)")
                                    .build(w, cx)
                            })
                            .on_click(move |_, _, cx| {
                                let next: Vec<String> =
                                    folders(cx).into_iter().filter(|x| *x != f2).collect();
                                configuration::update(cx, ARCHIVE_SETTING, Value::from(next));
                            }),
                    ),
            );
        }
        header = header
            .child(
                button("ca-add", icons::ADD, "Folder…")
                    .on_click(cx.listener(|this, _, _, cx| this.add_folder(cx))),
            )
            .child(
                button("ca-new", icons::NEW_FILE, "New File…")
                    .on_click(cx.listener(|this, _, window, cx| this.new_file(window, cx))),
            )
            .child(
                button("ca-refresh", icons::REFRESH, "")
                    .tooltip(|w, cx| Tooltip::new("Read the folders again").build(w, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.reindex(cx))),
            );

        // The list.
        let weak = cx.entity().downgrade();
        let db_label = if self.database.is_empty() {
            "All databases".to_owned()
        } else {
            self.database.clone()
        };
        let db_now = self.database.clone();
        let filters = div()
            .flex()
            .gap(px(6.))
            .child(div().flex_1().child(Input::new(&self.query).small()))
            .child(
                Button::new("ca-db")
                    .label(db_label)
                    .dropdown_caret(true)
                    .small()
                    .dropdown_menu(move |mut menu, _, _| {
                        for d in std::iter::once(String::new()).chain(databases.iter().cloned()) {
                            let weak = weak.clone();
                            let label = if d.is_empty() {
                                "All databases".to_owned()
                            } else {
                                d.clone()
                            };
                            menu =
                                menu.item(PopupMenuItem::new(label).checked(d == db_now).on_click(
                                    move |_, _, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            this.database = d.clone();
                                            cx.notify();
                                        });
                                    },
                                ));
                        }
                        menu
                    }),
            );
        let rows = shown.clone();
        let current_path = current.as_ref().map(|f| f.path.clone());
        let weak = cx.entity().downgrade();
        let file_list = uniform_list("ca-rows", rows.len(), move |range, _, cx| {
            range
                .map(|i| {
                    let f = &rows[i];
                    // Covers only for PS2 games (the archive also holds other consoles' files).
                    let serial = f
                        .serial
                        .clone()
                        .filter(|s| game_art::known_game("ps2", s).is_some());
                    let cover = match &serial {
                        Some(s) => game_art::cover(
                            cx,
                            &Game {
                                system: "ps2".into(),
                                serial: s.clone(),
                                title: f.title.clone(),
                                file: String::new(),
                            },
                        ),
                        None => game_art::Cover::None,
                    };
                    let is_sel = current_path.as_ref() == Some(&f.path);
                    let (weak, path) = (weak.clone(), f.path.clone());
                    div()
                        .id(("ca-row", i))
                        .w_full()
                        .h(px(52.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(8.))
                        .cursor_pointer()
                        .when(is_sel, |d| d.bg(rgb(0x04395e)))
                        .when(!is_sel, |d| d.hover(|s| s.bg(theme::list_hover())))
                        .child(
                            div()
                                .w(px(32.))
                                .flex_none()
                                .child(run_info::cover_box_sized(cover, &f.title, 32.)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(f.title.clone()))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(theme::description_foreground())
                                        .child(match &f.serial {
                                            Some(s) => format!("{} · {s}", f.database),
                                            None => f.database.clone(),
                                        }),
                                ),
                        )
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.selected = Some(path.clone());
                                cx.notify();
                            });
                        })
                })
                .collect()
        })
        .flex_1();
        let weak_q = cx.entity().downgrade();
        let list_pane = div()
            .flex()
            .flex_col()
            .w(px(380.))
            .flex_none()
            .gap(px(6.))
            .child(filters)
            .when_some(running_serial.clone(), |d, s| {
                let s2 = normalize_serial(&s);
                d.child(
                    div()
                        .id("ca-running")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_color(theme::text_link())
                        .cursor_pointer()
                        .hover(|st| st.underline())
                        .child(icon(icons::TARGET, px(14.)))
                        .child(format!("The running game ({s})"))
                        .on_click(move |_, window, cx| {
                            let _ = weak_q.update(cx, |this, cx| {
                                this.query
                                    .update(cx, |q, cx| q.set_value(s2.clone(), window, cx));
                            });
                        }),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .rounded(px(3.))
                    .child(file_list),
            )
            .when(self.files.is_some() && shown.is_empty(), |d| {
                d.child(
                    div()
                        .text_color(theme::description_foreground())
                        .child("No files match."),
                )
            });

        // The file shown.
        let detail: AnyElement = match current {
            None => div().into_any_element(),
            Some(file) => {
                let fields = self
                    .doc
                    .as_ref()
                    .map(model::header_fields)
                    .unwrap_or_default();
                let serial = file
                    .serial
                    .clone()
                    .or_else(|| fields.get("gameid").map(|g| normalize_serial(g)));
                let known = serial
                    .as_deref()
                    .and_then(|s| game_art::known_game("ps2", s));
                let title = fields
                    .get("name")
                    .filter(|n| !n.is_empty())
                    .cloned()
                    .or_else(|| known.map(|k| k.title.clone()))
                    .unwrap_or_else(|| file.title.clone());
                let cover = match (&serial, known) {
                    (Some(s), Some(k)) => game_art::cover(
                        cx,
                        &Game {
                            system: "ps2".into(),
                            serial: s.clone(),
                            title: k.title.clone(),
                            file: String::new(),
                        },
                    ),
                    _ => game_art::Cover::None,
                };
                let is_running =
                    serial.is_some() && running_serial.as_deref().map(normalize_serial) == serial;
                let dirty = self.dirty(cx);
                let all = self.all_cheats();
                let chosen = all.iter().filter(|(k, ..)| self.picked.contains(k)).count();
                let codes_of = |list: &[&((usize, usize), model::ArchiveCheat, String)]| {
                    list.iter()
                        .map(|(_, c, _)| format!("{}\n{}", c.name, c.codes.join("\n")))
                        .collect::<Vec<_>>()
                        .join("\n\n")
                };
                let copy_text = {
                    let picked: Vec<_> = all
                        .iter()
                        .filter(|(k, ..)| self.picked.contains(k))
                        .collect();
                    if picked.is_empty() {
                        codes_of(&all.iter().collect::<Vec<_>>())
                    } else {
                        codes_of(&picked)
                    }
                };
                let connected = running.is_some();
                let mut toolbar = div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(4.))
                    .py(px(2.))
                    .bg(rgb(0x252526))
                    .child(
                        tool(
                            "ca-mode-cheats",
                            icons::LIST_TREE,
                            "Cheats",
                            true,
                            self.mode == Mode::Cheats,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if this.dirty(cx) {
                                this.doc = Some(model::parse_archive(&this.text.read(cx).value()));
                            }
                            this.mode = Mode::Cheats;
                            cx.notify();
                        })),
                    )
                    .child(
                        tool(
                            "ca-mode-text",
                            icons::EDIT,
                            if dirty { "Text •" } else { "Text" },
                            true,
                            self.mode == Mode::Text,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.mode = Mode::Text;
                            cx.notify();
                        })),
                    )
                    .child(div().flex_1());
                if self.mode == Mode::Cheats {
                    let n = all.len();
                    let all_keys: Vec<(usize, usize)> = all.iter().map(|(k, ..)| *k).collect();
                    toolbar = toolbar
                        .child(div().text_color(theme::description_foreground()).child(if chosen > 0 {
                            format!("{chosen} of {n} picked")
                        } else {
                            format!("{n} cheats")
                        }))
                        .child(
                            tool("ca-all", icons::CHECK_ALL, if chosen == n && n > 0 { "None" } else { "All" }, n > 0, false)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.picked.len() == all_keys.len() {
                                        this.picked.clear();
                                    } else {
                                        this.picked = all_keys.iter().copied().collect();
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(tool("ca-copy", icons::COPY, "Copy", n > 0, false).on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                            output::log(cx, "Copied the cheats.");
                        }))
                        .child(
                            tool("ca-add-list", icons::ADD, "Add to Cheat List", n > 0 && connected, true)
                                .tooltip(move |w, cx| {
                                    Tooltip::new(if connected {
                                        "Put the picked cheats (or all) in the running game's cheat list"
                                    } else {
                                        "Start the game first"
                                    })
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if connected {
                                        this.add_to_list(cx)
                                    }
                                })),
                        );
                } else {
                    toolbar = toolbar
                        .child(
                            tool("ca-revert", icons::DISCARD, "Revert", dirty, false).on_click(
                                cx.listener(|this, _, window, cx| {
                                    let saved = this.saved_text.clone();
                                    this.loading = true;
                                    this.text.update(cx, |s, cx| s.set_value(saved, window, cx));
                                    this.loading = false;
                                    cx.notify();
                                }),
                            ),
                        )
                        .child(tool("ca-save", icons::SAVE, "Save", dirty, true).on_click(
                            cx.listener(move |this, _, _, cx| {
                                if dirty {
                                    this.save(cx)
                                }
                            }),
                        ));
                }
                let body: AnyElement = if self.mode == Mode::Text {
                    div()
                        .id("ca-text")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .rounded(px(2.))
                        .border_1()
                        .border_color(theme::input_border())
                        .bg(theme::input_bg())
                        .font_family(theme::MONO_FONT)
                        .child(Textarea::new(&self.text).appearance(false))
                        .into_any_element()
                } else {
                    let mut cheats_el = div()
                        .id("ca-cheats")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .gap(px(2.));
                    let doc = self.doc.clone();
                    match doc.filter(|d| !d.folders.is_empty()) {
                        None => {
                            cheats_el = cheats_el.child(
                                div()
                                    .text_color(theme::description_foreground())
                                    .child("No cheats in this file."),
                            )
                        }
                        Some(doc) => {
                            let several = doc.folders.len() > 1;
                            for (fi, f) in doc.folders.iter().enumerate() {
                                let open = !self.collapsed.contains(&fi);
                                if !f.name.is_empty() || several {
                                    cheats_el = cheats_el.child(
                                        div()
                                            .id(("ca-section", fi))
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .py(px(4.))
                                            .cursor_pointer()
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .child(icon(
                                                if open {
                                                    icons::CHEVRON_DOWN
                                                } else {
                                                    icons::CHEVRON_RIGHT
                                                },
                                                px(14.),
                                            ))
                                            .child(if f.name.is_empty() {
                                                "Cheats".to_owned()
                                            } else {
                                                f.name.clone()
                                            })
                                            .child(
                                                div()
                                                    .text_color(theme::description_foreground())
                                                    .child(f.cheats.len().to_string()),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this.collapsed.remove(&fi) {
                                                    this.collapsed.insert(fi);
                                                }
                                                cx.notify();
                                            })),
                                    );
                                }
                                if !open {
                                    continue;
                                }
                                for (ci, c) in f.cheats.iter().enumerate() {
                                    let key = (fi, ci);
                                    let on = self.picked.contains(&key);
                                    cheats_el = cheats_el.child(
                                        div()
                                            .id(SharedString::from(format!("ca-cheat-{fi}-{ci}")))
                                            .flex()
                                            .gap(px(8.))
                                            .p(px(6.))
                                            .rounded(px(3.))
                                            .cursor_pointer()
                                            .when(on, |d| d.bg(rgba(0x0078d41f)))
                                            .hover(|s| s.bg(theme::list_hover()))
                                            .child(div().pt(px(1.)).child(checkbox(on)))
                                            .child(
                                                div()
                                                    .flex()
                                                    .flex_col()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .gap(px(4.))
                                                            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(c.name.clone()))
                                                            .when(!c.credits.is_empty(), |d| {
                                                                d.child(
                                                                    div()
                                                                        .text_color(theme::description_foreground())
                                                                        .child(format!("· {}", c.credits.join(", "))),
                                                                )
                                                            }),
                                                    )
                                                    .when(!c.notes.is_empty(), |d| {
                                                        d.child(div().text_color(theme::description_foreground()).child(c.notes.join(" ")))
                                                    })
                                                    .child(
                                                        div()
                                                            .font_family(theme::MONO_FONT)
                                                            .text_size(px(12.))
                                                            .children(c.codes.iter().map(|code| div().child(code.clone())).collect::<Vec<_>>()),
                                                    ),
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !this.picked.remove(&key) {
                                                    this.picked.insert(key);
                                                }
                                                cx.notify();
                                            })),
                                    );
                                }
                            }
                        }
                    }
                    cheats_el.into_any_element()
                };
                let format_name = self.doc.as_ref().map(|d| d.format.name());
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_none()
                                    .child(run_info::cover_box_sized(cover, &title, 72.)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_size(px(16.))
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .child(title.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap(px(4.))
                                            .when_some(serial.clone(), |d, s| {
                                                d.child(badge(s, false))
                                            })
                                            .when_some(
                                                known
                                                    .map(|k| k.region.clone())
                                                    .filter(|r| !r.is_empty()),
                                                |d, r| d.child(badge(r, false)),
                                            )
                                            .child(badge(file.database.clone(), false))
                                            .when_some(format_name, |d, f| {
                                                d.child(badge(f.to_owned(), false))
                                            })
                                            .when(is_running, |d| {
                                                d.child(badge("Running now".into(), true))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(theme::description_foreground())
                                            .child(file.path.display().to_string()),
                                    ),
                            ),
                    )
                    .child(toolbar)
                    .child(body)
                    .into_any_element()
            }
        };

        page.child(header)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(18.))
                    .child(list_pane)
                    .child(detail),
            )
            .into_any_element()
    }
}
