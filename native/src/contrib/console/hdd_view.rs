//! The HDD browser: the partitions of a PS2 hard disk image, installed games with their icons and titles, and the
//! files in each (PFS), to look at and to export. A folder with a save in it (as in __common) shows that one's icon.
//! The image is only ever read, a folder at a time as it is opened (apa_pfs.rs), and never on the UI thread. The PS2
//! pack's `hddEditor.ts`.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, PathPromptOptions, Render,
    ScrollStrategy, StatefulInteractiveElement, Styled, UniformListScrollHandle, Window,
    component::tooltip::Tooltip, div, prelude::FluentBuilder, px, rgb, uniform_list,
};

use super::{
    apa_pfs::{self as disk, Copied, Disk, Item, Kind, Partition, Pfs, Progress, Table, What},
    cdp::pb,
    cheats::plural,
    devices::size_text,
    memory_card_view::{
        bar, details, frame, inserted, known_slots, link, list_row, message, moment, notice,
        same_text, slot_with, variant,
    },
    save_icon,
    save_icon_view::{self, SaveIcons, Stage},
};
use crate::{
    base::icons::{self, icon, icon16},
    contrib::files as text_files,
    platform::{
        commands::{self, Command},
        contributions::{self, EditorInput, EditorInstance, EditorTitleAction},
        dialogs,
        menus::{self, MenuEntry},
        output,
    },
    theme,
    workbench::{editors, page, parts},
};

const HDD: &str = "console.hddBrowser";
const WARNING: u32 = 0xcca700;
/// The largest icon file read.
const MAX_ICON: u64 = 4 << 20;

pub fn register(cx: &mut App) {
    contributions::register_editor_type(cx, HDD, |input, _, cx| {
        let path = (input.resource != HDD).then(|| PathBuf::from(input.resource.as_ref()));
        let view = cx.new(|cx| Hdd::new(path, cx));
        let mut instance = EditorInstance::new(view.clone());
        instance.focus = Some(std::rc::Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    // The PS2 pack's `fileEditors` name it.
    contributions::register_named_editor(cx, "ps2.hdd", |path| input(Some(path)));
    contributions::register_editor_title_action(
        cx,
        EditorTitleAction {
            command: text_files::REOPEN_AS_TEXT,
            icon: icons::FILE_BINARY,
            title: "Reopen as Bytes",
            when: std::rc::Rc::new(|i| i.type_id == HDD && i.resource != HDD),
        },
    );
    commands::register(
        cx,
        Command::with_arg(HDD, "PS2 HDD Browser", |arg, window, cx| {
            show(
                arg.map(|a| PathBuf::from(a.as_ref())).as_deref(),
                window,
                cx,
            )
        })
        .category("Run"),
    );
    menus::register(
        cx,
        MenuEntry::new("view", "1_game", 3.2, HDD).in_submenu(super::EMULATOR_MENU),
    );
    menus::register(cx, MenuEntry::new("run", "4_views", 4., HDD));
}

/// The editor of an image, or the page that asks for one.
fn input(path: Option<&Path>) -> EditorInput {
    EditorInput {
        type_id: HDD,
        resource: path
            .map_or_else(|| HDD.into(), |p| p.display().to_string())
            .into(),
        title: path
            .and_then(Path::file_name)
            .map_or_else(|| "PS2 HDD".into(), |n| n.to_string_lossy().into_owned())
            .into(),
        icon: icons::SERVER,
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

/// What was read of a partition.
#[derive(Clone, Default)]
struct Info {
    icons: SaveIcons,
    /// The files of its attribute area.
    header: Vec<Item>,
    pfs: Option<Pfs>,
    /// Why there are no files to show, or a warning about them.
    note: Option<String>,
}

/// A folder's entries, and its save's icon when it has one.
#[derive(Clone, Default)]
struct Folder {
    items: Vec<Item>,
    icons: Option<SaveIcons>,
}

fn read_small(
    disk: &mut Disk<std::fs::File>,
    p: &Partition,
    fs: Option<&Pfs>,
    items: &[Item],
    name: &str,
) -> Option<Vec<u8>> {
    let item = items
        .iter()
        .find(|i| i.kind == Kind::File && i.name.eq_ignore_ascii_case(name))
        .filter(|i| i.size <= MAX_ICON)?;
    let mut out = Vec::new();
    disk.file(p, fs, item, &mut |b| {
        out.extend_from_slice(b);
        Ok(())
    })
    .ok()?;
    Some(out)
}

fn read_info(path: &Path, p: &Partition) -> Result<Info, String> {
    let mut disk = Disk::open(path)?;
    let header = disk.attributes(p).unwrap_or_default();
    let mut out = Info::default();
    if let Some(sys) = read_small(&mut disk, p, None, &header, "icon.sys")
        .and_then(|b| save_icon::parse_install_sys(&b))
    {
        out.icons = save_icon_view::icons_of(Ok(sys), |name| {
            read_small(&mut disk, p, None, &header, name)
        });
    }
    out.header = header;
    match p.unsupported() {
        Some(why) => out.note = Some(why.into()),
        None => match disk.pfs(p) {
            Ok(fs) => {
                out.pfs = Some(fs);
                out.note = fs.unclean.then(|| {
                    "The console stopped while it wrote to this partition: its newest changes may not show here."
                        .into()
                });
            }
            Err(e) => out.note = Some(e),
        },
    }
    Ok(out)
}

fn read_folder(path: &Path, p: &Partition, fs: &Pfs, at: Option<&Item>) -> Result<Folder, String> {
    let mut disk = Disk::open(path)?;
    let items = match at {
        Some(folder) => disk.list(p, fs, folder)?,
        None => disk.root(p, fs)?,
    };
    let icons = read_small(&mut disk, p, Some(fs), &items, "icon.sys")
        .and_then(|b| save_icon::parse_icon_sys(&b).ok())
        .map(|sys| {
            save_icon_view::icons_of(Ok(sys), |name| {
                read_small(&mut disk, p, Some(fs), &items, name)
            })
        });
    Ok(Folder { items, icons })
}

struct Image {
    size: u64,
    table: Table,
    /// Per partition, once it is read.
    infos: Vec<Option<Info>>,
}

struct Job {
    progress: Arc<Progress>,
    what: String,
}

pub struct Hdd {
    focus: FocusHandle,
    stage: Entity<Stage>,
    /// None for the page that asks for an image.
    path: Option<PathBuf>,
    image: Option<Image>,
    selected: usize,
    /// Which of the partition's icons: in the list, deleting.
    which: usize,
    /// The folders opened in the partition, from the top.
    crumbs: Vec<Item>,
    folder: Option<Result<Folder, String>>,
    reading: bool,
    job: Option<Job>,
    message: Option<(String, bool)>,
    list: UniformListScrollHandle,
    /// Count the images and the folders opened, so that what comes back for an earlier one is dropped.
    turn: usize,
    folder_turn: usize,
}

impl Drop for Hdd {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.progress.stop.store(true, Ordering::Relaxed);
        }
    }
}

impl Hdd {
    fn new(path: Option<PathBuf>, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.release(cx)).detach();
        let mut this = Self {
            focus: cx.focus_handle(),
            stage: cx.new(|cx| Stage::new(icons::DATABASE, cx)),
            path,
            image: None,
            selected: 0,
            which: 0,
            crumbs: Vec::new(),
            folder: None,
            reading: false,
            job: None,
            message: None,
            list: UniformListScrollHandle::new(),
            turn: 0,
            folder_turn: 0,
        };
        this.load(cx);
        this
    }

    fn release(&mut self, cx: &mut App) {
        self.release_folder(cx);
        for info in self.image.iter_mut().flat_map(|i| &mut i.infos).flatten() {
            info.icons.release(cx);
        }
        self.image = None;
    }

    fn release_folder(&mut self, cx: &mut App) {
        if let Some(Ok(Folder {
            icons: Some(mut icons),
            ..
        })) = self.folder.take()
        {
            icons.release(cx);
        }
    }

    /// Reads the partition table, then each partition in turn.
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.path.clone() else {
            return;
        };
        self.turn += 1;
        self.folder_turn += 1;
        let turn = self.turn;
        self.release(cx);
        self.reading = true;
        self.crumbs.clear();
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let from = path.clone();
            let read = executor.spawn(async move {
                let mut disk = Disk::open(&from)?;
                Ok::<_, String>((disk.size, disk.table()?))
            });
            let result = read.await;
            let partitions = this.update(cx, |this, cx| {
                if this.turn != turn {
                    return Vec::new();
                }
                this.reading = false;
                cx.notify();
                match result {
                    Ok((size, table)) => {
                        let partitions = table.partitions.clone();
                        this.image = Some(Image {
                            size,
                            infos: vec![None; partitions.len()],
                            table,
                        });
                        this.selected = this.selected.min(partitions.len().saturating_sub(1));
                        partitions
                    }
                    Err(e) => {
                        this.message = Some((e, true));
                        Vec::new()
                    }
                }
            });
            for (i, p) in partitions.unwrap_or_default().into_iter().enumerate() {
                let path = path.clone();
                let info = executor.spawn(async move { read_info(&path, &p) }).await;
                let going = this.update(cx, |this, cx| {
                    let Some(image) = this.image.as_mut().filter(|_| this.turn == turn) else {
                        return false;
                    };
                    image.infos[i] = Some(info.unwrap_or_else(|e| Info {
                        note: Some(e),
                        ..Info::default()
                    }));
                    if i == this.selected {
                        this.show_icon(cx);
                        this.open_folder(Vec::new(), cx);
                    }
                    cx.notify();
                    true
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    fn pick(window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Open PS2 Hard Disk Image".into()),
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

    fn partition(&self) -> Option<&Partition> {
        self.image.as_ref()?.table.partitions.get(self.selected)
    }

    fn info(&self) -> Option<&Info> {
        self.image.as_ref()?.infos.get(self.selected)?.as_ref()
    }

    fn select(&mut self, i: usize, cx: &mut Context<Self>) {
        self.selected = i;
        self.which = 0;
        self.show_icon(cx);
        self.open_folder(Vec::new(), cx);
        cx.notify();
    }

    fn show_icon(&mut self, cx: &mut Context<Self>) {
        let icons = self.info().map(|i| i.icons.clone());
        let which = self.which;
        self.stage
            .update(cx, |s, cx| s.show(icons.as_ref(), which, cx));
    }

    /// Opens the folder at the end of `crumbs`, the partition's top one when there is none.
    fn open_folder(&mut self, crumbs: Vec<Item>, cx: &mut Context<Self>) {
        self.release_folder(cx);
        self.folder_turn += 1;
        let turn = self.folder_turn;
        let at = crumbs.last().cloned();
        self.crumbs = crumbs;
        cx.notify();
        let (Some(path), Some(p), Some(fs)) = (
            self.path.clone(),
            self.partition().cloned(),
            self.info().and_then(|i| i.pfs),
        ) else {
            return;
        };
        let task = cx
            .background_executor()
            .spawn(async move { read_folder(&path, &p, &fs, at.as_ref()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.folder_turn == turn {
                    this.folder = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    // ── Export ───────────────────────────────────────────────────────────────

    /// Copies `what` of the partition into a folder the user picks.
    fn export(&mut self, what: What, name: String, cx: &mut Context<Self>) {
        let (Some(p), Some(path)) = (self.partition().cloned(), self.path.clone()) else {
            return;
        };
        if self.job.is_some() {
            return;
        }
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(format!("Export {name} Here").into()),
            },
        );
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(folders))) = answer.await else {
                return;
            };
            let Some(folder) = folders.into_iter().next() else {
                return;
            };
            let progress = Arc::new(Progress::default());
            let shared = progress.clone();
            let Ok(Some(task)) = this.update(cx, |this, cx| {
                // Another was started while the dialog was open.
                if this.job.is_some() {
                    return None;
                }
                this.job = Some(Job {
                    progress: progress.clone(),
                    what: name.clone(),
                });
                this.message = None;
                Self::follow(cx);
                cx.notify();
                Some(cx.background_executor().spawn(async move {
                    disk::copy_out(Disk::open(&path)?, &p, &what, &folder, &shared)
                }))
            }) else {
                return;
            };
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.job = None;
                this.message = Some(match result {
                    Ok(done) => {
                        for s in &done.skipped {
                            output::log(cx, format!("[warning] Exporting {name}: {s}"));
                        }
                        outcome(&name, &done)
                    }
                    Err(e) => (format!("{name} was not exported: {e}"), true),
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Draws the progress a few times a second while a copy runs.
    fn follow(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let going = this.update(cx, |this, cx| {
                    cx.notify();
                    this.job.is_some()
                });
                if !going.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    // ── What it shows ────────────────────────────────────────────────────────

    fn head(&self, used: Option<u64>, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .path
            .as_deref()
            .and_then(Path::file_name)
            .unwrap_or_default();
        let about = match (&self.image, used) {
            (Some(image), Some(used)) => [
                "PS2 hard disk".to_owned(),
                plural(image.table.partitions.len(), "partition"),
                format!(
                    "{} of {} partitioned",
                    size_text(used),
                    size_text(image.size)
                ),
                "read only".into(),
            ]
            .join(" · "),
            _ if self.reading => "Reading the partition table…".into(),
            _ => "PS2 hard disk".into(),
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
            .child(page::muted(about).min_w_0().truncate())
            .child(div().flex_1())
            .child(
                page::tool(
                    "hdd-reload",
                    icons::REFRESH,
                    Some("Reload".into()),
                    true,
                    false,
                )
                .flex_none()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.message = None;
                    this.load(cx)
                })),
            )
    }

    fn partitions(&self, cx: &mut Context<Self>) -> impl IntoElement {
        struct Row {
            name: String,
            size: String,
            icons: SaveIcons,
        }
        let rows: Vec<Row> = self
            .image
            .iter()
            .flat_map(|i| i.table.partitions.iter().zip(&i.infos))
            .map(|(p, info)| Row {
                name: p.name.clone(),
                size: size_text(p.size()),
                icons: info.as_ref().map(|i| i.icons.clone()).unwrap_or_default(),
            })
            .collect();
        let weak = cx.entity().downgrade();
        let selected = self.selected;
        let list = uniform_list("hdd-partitions", rows.len(), move |range, _, _| {
            range
                .map(|i| {
                    let r = &rows[i];
                    let title = r.icons.sys.as_ref().and_then(|s| s.title.as_deref());
                    // The console's own partitions start so.
                    let fallback = if r.name.starts_with("__") {
                        icons::SERVER
                    } else {
                        icons::DATABASE
                    };
                    let weak = weak.clone();
                    list_row(
                        ("hdd-partition", i),
                        i == selected,
                        save_icon_view::small(Some(&r.icons), fallback),
                        title.unwrap_or(&r.name),
                        title.map(|_| &r.name[..]),
                        [r.size.clone(), String::new()],
                    )
                    .on_click(move |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.focus.focus(window, cx);
                            this.select(i, cx)
                        });
                    })
                })
                .collect()
        })
        .track_scroll(&self.list)
        .flex_1();
        div()
            .w(px(300.))
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(4.))
            .border_1()
            .border_color(theme::widget_border())
            .child(list)
    }

    fn preview(&self, p: &Partition, cx: &mut Context<Self>) -> impl IntoElement {
        let info = self.info();
        let icons = info.map(|i| i.icons.clone()).unwrap_or_default();
        let title = icons.sys.as_ref().and_then(|s| s.title.clone());
        // The second is the first's: a disk has no icon for copying.
        let variants = icons.variants();
        let size = match p.parts.len() {
            1 => size_text(p.size()),
            n => format!("{} ({n} parts)", size_text(p.size())),
        };
        let top =
            div()
                .flex()
                .flex_none()
                .gap(px(16.))
                .when(icons.models[0].is_some(), |d| {
                    d.child(div().size(px(180.)).flex_none().child(self.stage.clone()))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(title.unwrap_or_else(|| p.name.clone())),
                        )
                        .child(details([
                            ("Partition", p.name.clone()),
                            ("Kind", p.kind_name()),
                            ("Size", size),
                            ("Start", format!("sector 0x{:x}", p.parts[0].0)),
                            ("Created", moment(p.created)),
                        ]))
                        .when(variants.len() > 1, |d| {
                            d.child(div().flex().gap(px(4.)).children(variants.into_iter().map(
                                |v| {
                                    variant(["List", "Copy", "Delete"][v], v == self.which)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.which = v;
                                            this.show_icon(cx);
                                            cx.notify();
                                        }))
                                },
                            )))
                        }),
                );
        let header = info.map(|i| i.header.clone()).unwrap_or_default();
        div()
            .id("hdd-preview")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(top)
            .when(!header.is_empty(), |d| {
                d.child(section("Partition header"))
                    .children(header.into_iter().enumerate().map(|(i, f)| {
                        let (what, name) = (What::One(f.clone()), f.name.clone());
                        item_row(("hdd-header", i), &f, None).child(
                            parts::action_button(format!("hdd-export-header-{i}"), icons::SAVE)
                                .tooltip(|w, cx| Tooltip::new("Export this file…").build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.export(what.clone(), name.clone(), cx)
                                })),
                        )
                    }))
            })
            .child(section("Files"))
            .child(self.files(p, info, cx))
    }

    fn files(&self, p: &Partition, info: Option<&Info>, cx: &mut Context<Self>) -> AnyElement {
        let Some(info) = info else {
            return page::muted("Reading…").into_any_element();
        };
        let note = info.note.clone();
        if info.pfs.is_none() {
            return page::muted(note.unwrap_or_default()).into_any_element();
        }
        let names = std::iter::once(&p.name).chain(self.crumbs.iter().map(|c| &c.name));
        let crumbs = names.enumerate().map(|(i, name)| {
            div()
                .flex()
                .items_center()
                .when(i > 0, |d| {
                    d.child(
                        icon(icons::CHEVRON_RIGHT, px(12.))
                            .text_color(theme::description_foreground()),
                    )
                })
                .child(
                    link(format!("hdd-crumb-{i}"), name.clone()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            let crumbs = this.crumbs[..i.min(this.crumbs.len())].to_vec();
                            this.open_folder(crumbs, cx)
                        },
                    )),
                )
        });
        let all = match self.crumbs.last() {
            Some(folder) => (What::One(folder.clone()), folder.name.clone()),
            None => (What::Partition, p.name.clone()),
        };
        let bar =
            div()
                .flex()
                .flex_none()
                .flex_wrap()
                .items_center()
                .gap(px(2.))
                .text_size(px(12.))
                .children(crumbs)
                .child(div().flex_1())
                .child(
                    page::tool(
                        "hdd-export-all",
                        icons::SAVE,
                        Some("Export All…".into()),
                        self.job.is_none(),
                        false,
                    )
                    .tooltip(|w, cx| {
                        Tooltip::new("Everything in this folder, with the folders inside it")
                            .build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.export(all.0.clone(), all.1.clone(), cx)
                    })),
                );
        let content = match &self.folder {
            None => page::muted("Reading…").into_any_element(),
            Some(Err(e)) => {
                page::muted(format!("This folder does not read. {e}")).into_any_element()
            }
            Some(Ok(f)) if f.items.is_empty() => page::muted("Empty.").into_any_element(),
            Some(Ok(f)) => self.items(f, cx).into_any_element(),
        };
        let save = match &self.folder {
            Some(Ok(Folder {
                icons: Some(icons), ..
            })) => icons.sys.as_ref().map(|sys| {
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .child(save_icon_view::small(Some(icons), icons::SAVE))
                    .children(sys.title.clone())
            }),
            _ => None,
        };
        // Room for some files on a low page, which scrolls then.
        div()
            .flex_1()
            .flex_shrink_0()
            .min_h(px(200.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(note.map(|n| notice(true, n)))
            .child(bar)
            .children(save)
            .child(content)
            .into_any_element()
    }

    fn items(&self, folder: &Folder, cx: &mut Context<Self>) -> impl IntoElement {
        let items = folder.items.clone();
        let weak = cx.entity().downgrade();
        uniform_list("hdd-items", items.len(), move |range, _, _| {
            range
                .map(|i| {
                    let item = &items[i];
                    let (open, export) = (weak.clone(), weak.clone());
                    let (own, copied) = (item.clone(), item.clone());
                    let enter = (item.kind == Kind::Folder).then_some(
                        move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                            let _ = open.update(cx, |this, cx| {
                                let mut crumbs = this.crumbs.clone();
                                crumbs.push(own.clone());
                                this.open_folder(crumbs, cx)
                            });
                        },
                    );
                    let row = item_row(("hdd-item", i), item, Some(moment(item.modified)));
                    let row = match enter {
                        Some(enter) => row.cursor_pointer().on_click(enter),
                        None => row,
                    };
                    if item.kind == Kind::Other {
                        return row.child(div().w(px(22.)));
                    }
                    row.child(
                        parts::action_button(format!("hdd-export-{i}"), icons::SAVE)
                            .tooltip(|w, cx| Tooltip::new("Export…").build(w, cx))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                let (what, name) = (What::One(copied.clone()), copied.name.clone());
                                let _ = export.update(cx, |this, cx| this.export(what, name, cx));
                            }),
                    )
                })
                .collect()
        })
        .flex_1()
    }

    fn progress(&self, job: &Job, cx: &mut Context<Self>) -> impl IntoElement {
        let p = &job.progress;
        let now = p.now.lock().map(|n| n.clone()).unwrap_or_default();
        let text = format!(
            "Exporting {}: {}, {}{}",
            job.what,
            plural(p.files.load(Ordering::Relaxed) as usize, "file"),
            size_text(p.bytes.load(Ordering::Relaxed)),
            if now.is_empty() || now == job.what {
                String::new()
            } else {
                format!(" · {now}")
            }
        );
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(
                page::tool(
                    "hdd-stop",
                    icons::DEBUG_STOP,
                    Some("Stop".into()),
                    true,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(job) = &this.job {
                        job.progress.stop.store(true, Ordering::Relaxed);
                    }
                    cx.notify();
                })),
            )
            .child(page::muted(text).min_w_0().truncate())
    }

    fn notices(&self, cx: &App) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(slot) = self
            .path
            .as_ref()
            .and_then(|p| slot_with(known_slots(cx), p, same_text))
        {
            out.push(format!(
                "In {slot} of the running emulator. What it writes meanwhile shows after Reload."
            ));
        }
        if let Some(image) = &self.image {
            let problems = &image.table.problems;
            out.extend(problems.iter().take(3).cloned());
            if problems.len() > 3 {
                out.push(format!("And {} more.", problems.len() - 3));
            }
        }
        out
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.image.as_ref().map_or(0, |i| i.table.partitions.len());
        let next = match event.keystroke.key.as_str() {
            "down" => self.selected + 1,
            "up" if self.selected > 0 => self.selected - 1,
            _ => return,
        };
        if next < count {
            self.list.scroll_to_item(next, ScrollStrategy::Nearest);
            self.select(next, cx);
        }
        cx.stop_propagation();
    }

    /// The page without an image: it asks for one.
    fn ask(&self, cx: &mut Context<Self>) -> AnyElement {
        let slots = inserted(cx, pb::StorageKind::HardDisk);
        let actions = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(8.))
            .child(
                parts::primary_button("hdd-open", "Open Image…")
                    .cursor_pointer()
                    .on_click(cx.listener(|_, _, window, cx| Self::pick(window, cx))),
            )
            .children(slots.into_iter().enumerate().map(|(i, (slot, path))| {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                link(format!("hdd-slot-{i}"), format!("{slot}: {name}"))
                    .on_click(move |_, window, cx| show(Some(&path), window, cx))
            }))
            .into_any_element();
        page::empty(
            icons::SERVER,
            "The partitions of a PS2 hard disk image and the files in them, to look at and to export. Raw images \
             only (.raw, .img, .hdd), not compressed ones. The image is only read.",
            Some(actions),
        )
    }
}

fn section(title: &'static str) -> impl IntoElement {
    page::muted(title)
        .flex_none()
        .mt(px(8.))
        .text_size(px(12.))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
}

fn item_row(
    id: impl Into<gpui_kit::ElementId>,
    item: &Item,
    modified: Option<String>,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let glyph = match item.kind {
        Kind::Folder => icons::FOLDER,
        Kind::File => icons::FILE,
        Kind::Other => icons::QUESTION,
    };
    let problem = match item.kind {
        Kind::Other => item
            .problem
            .clone()
            .or_else(|| Some("A link or a device.".into())),
        _ => item.problem.clone(),
    };
    div()
        .id(id.into())
        .w_full()
        .h(px(24.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .pl(px(4.))
        .text_size(px(12.))
        .rounded(px(3.))
        .hover(|s| s.bg(theme::list_hover()))
        .child(icon16(glyph).text_color(theme::description_foreground()))
        .child(div().min_w_0().truncate().child(item.name.clone()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(WARNING))
                .children(problem),
        )
        .children(modified.map(|m| page::muted(m).w(px(110.)).flex_none()))
        .child(
            div()
                .w(px(90.))
                .flex_none()
                .text_right()
                .when(item.kind == Kind::File, |d| d.child(item.size.to_string())),
        )
}

/// What the page says when a copy has ended, and whether something is wrong.
fn outcome(name: &str, done: &Copied) -> (String, bool) {
    let copied = format!("{}, {}", plural(done.files, "file"), size_text(done.bytes));
    if done.stopped {
        return (
            format!("Stopped exporting {name}. {copied} were copied before that."),
            false,
        );
    }
    let first = match done.skipped.as_slice() {
        [] => {
            return (
                format!("Exported {copied} to {}", done.path.display()),
                false,
            );
        }
        [one] => format!("One did not come out as it should: {one}"),
        [one, rest @ ..] => format!(
            "{} did not come out as they should (the Output lists them): {one}",
            rest.len() + 1
        ),
    };
    if done.files == 0 {
        return (format!("Nothing was exported from {name}. {first}"), true);
    }
    (
        format!("Exported {copied} to {}. {first}", done.path.display()),
        true,
    )
}

impl Focusable for Hdd {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Hdd {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = frame()
            .id("hdd-browser")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
            );
        if self.path.is_none() {
            return root.child(self.ask(cx)).into_any_element();
        }
        let used = self
            .image
            .as_ref()
            .map(|i| i.table.partitions.iter().map(Partition::size).sum::<u64>());
        let part = used
            .zip(self.image.as_ref())
            .map(|(used, i)| (used as f64 / i.size.max(1) as f64) as f32);
        root.child(self.head(used, cx))
            .children(part.map(bar))
            .children(self.notices(cx).into_iter().map(|n| notice(false, n)))
            .when_some(self.message.clone(), |d, (text, error)| {
                d.child(message(text, error))
            })
            .children(self.job.as_ref().map(|j| self.progress(j, cx)))
            .map(|d| match (self.partition(), &self.image) {
                (Some(p), _) => d.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .gap(px(16.))
                        .child(self.partitions(cx))
                        .child(self.preview(p, cx)),
                ),
                (None, Some(_)) => d.child(page::muted("No partitions on this disk.")),
                _ => d,
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_a_copy_ended() {
        let done = |files, skipped: &[&str], stopped| {
            outcome(
                "SAVES",
                &Copied {
                    path: PathBuf::from("out"),
                    files,
                    bytes: 2048,
                    skipped: skipped.iter().map(|s| s.to_string()).collect(),
                    stopped,
                },
            )
        };
        assert_eq!(
            done(2, &[], false),
            ("Exported 2 files, 2.0 KB to out".into(), false)
        );
        assert!(done(2, &["a: b"], false).0.contains("One did not"));
        assert!(done(2, &["a: b", "c: d"], false).0.contains("2 did not"));
        assert!(done(0, &["a: b"], false).0.starts_with("Nothing"));
        assert!(done(1, &[], true).0.starts_with("Stopped"));
    }
}
