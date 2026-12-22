//! The Code Porter (`web/src/contrib/console/codePorter.tsx`), as Code Designer's Cheat Porter: moves raw cheat codes
//! from one version of a game to another (NTSC to PAL, a demo to the release, one revision to the next). Each side
//! is EE RAM at the same moment in the game: a saved snapshot (Snapshot Manager), a dump file, or the emulator's
//! memory now. Port finds every address the codes use again in the target (cheat_porter.rs, off the UI thread) and
//! shows each line ported, how sure it is, how it was found and, when more than one place fits, the others to
//! choose from.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        Sizable,
        button::Button,
        input::{InputEvent, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};

use super::{
    cdp::{self, pb},
    cheat_porter::{self, CheatBlock, PortResult},
    cheats, snapshots, target,
};
use crate::{
    base::{
        icons::{self, Glyph, icon},
        storage,
    },
    platform::{contributions::EditorInput, dialogs, output},
    theme, workbench,
};

pub const CODE_PORTER: &str = "console.codePorter";
const EE_RAM: u64 = 32 << 20;
const CHUNK: u64 = 8 << 20;
const STORED: &str = "codePorter.codes";

pub fn show(window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(
        EditorInput {
            type_id: CODE_PORTER,
            resource: "console-code-porter".into(),
            title: "Code Porter".into(),
            icon: icons::REPO_FORKED,
            description: None,
        },
        true,
        window,
        cx,
    );
}

/// Where one side's EE RAM comes from.
#[derive(Clone, Debug, PartialEq)]
enum Side {
    None,
    Now,
    Snapshot(Box<snapshots::Snapshot>),
    File(PathBuf),
}

/// Every snapshot under the snapshots folder, newest first.
fn all_snapshots(cx: &App) -> Vec<snapshots::Snapshot> {
    let root = snapshots::root(crate::contrib::files::folder(cx).as_deref());
    let mut all: Vec<snapshots::Snapshot> = std::fs::read_dir(&root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .flat_map(|e| snapshots::list(&e.path()))
        .collect();
    all.sort_by_key(|s| std::cmp::Reverse(s.taken));
    all
}

fn side_label(side: &Side) -> String {
    match side {
        Side::None => "Choose…".into(),
        Side::Now => "Memory now (the running game)".into(),
        Side::Snapshot(s) => {
            let serial = s
                .game
                .as_ref()
                .and_then(|g| g["serial"].as_str())
                .map(|s| format!("{s} · "))
                .unwrap_or_default();
            format!("{serial}{} · {}", s.name, snapshots::local_stamp(s.taken))
        }
        Side::File(p) => p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

pub struct CodePorter {
    focus: FocusHandle,
    snapshots: Vec<snapshots::Snapshot>,
    source: Side,
    target: Side,
    codes: Entity<TextareaState>,
    busy: Option<String>,
    result: Option<(Vec<CheatBlock>, PortResult)>,
    /// An alternative chosen for an ambiguous line, by "block:line".
    chosen: HashMap<String, String>,
    show_log: bool,
    _subscription: Subscription,
}

impl CodePorter {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let codes = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx)
                .auto_grow(12, 40)
                .placeholder("Infinite Health\n20347A50 000003E7\n\nMax Money\n2034B110 05F5E0FF");
            s.set_value(storage::get_string(STORED).unwrap_or_default(), window, cx);
            s
        });
        let subscription = cx.subscribe(&codes, |_, codes, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                storage::set_soon(cx, STORED, codes.read(cx).value().to_string());
                cx.notify();
            }
        });
        Self {
            focus: cx.focus_handle(),
            snapshots: all_snapshots(cx),
            source: Side::None,
            target: if target::is_connected(cx) {
                Side::Now
            } else {
                Side::None
            },
            codes,
            busy: None,
            result: None,
            chosen: HashMap::new(),
            show_log: false,
            _subscription: subscription,
        }
    }

    fn blocks(&self, cx: &App) -> Vec<CheatBlock> {
        cheat_porter::parse_cheat_blocks(&self.codes.read(cx).value())
    }

    fn browse(&mut self, to: bool, cx: &mut Context<Self>) {
        let label = if to { "To" } else { "From" };
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(format!("{label}: an EE RAM dump (32 MiB)").into()),
            },
        );
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = answer.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| {
                    *this.side_mut(to) = Side::File(path);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn side_mut(&mut self, to: bool) -> &mut Side {
        if to {
            &mut self.target
        } else {
            &mut self.source
        }
    }

    fn port(&mut self, cx: &mut Context<Self>) {
        let blocks = self.blocks(cx);
        if blocks.is_empty() {
            output::log(
                cx,
                "[warning] Paste raw codes to port (a name line, then its codes).",
            );
            return;
        }
        self.busy = Some("Reading memory…".into());
        self.result = None;
        self.chosen.clear();
        cx.notify();
        let (source, target_side) = (self.source.clone(), self.target.clone());
        let conn = target::connection(cx);
        let progress = Arc::new(Mutex::new((0usize, 0usize)));
        cx.spawn(async move |this, cx| {
            let a = read_side(&source, conn.clone(), cx).await;
            let b = read_side(&target_side, conn, cx).await;
            let (a, b) = match (a, b) {
                (Ok(a), Ok(b)) => (a, b),
                (Err(e), _) | (_, Err(e)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.busy = None;
                        output::log(cx, format!("[error] Port: {e}"));
                        cx.notify();
                    });
                    return;
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.busy = Some("Porting…".into());
                cx.notify();
            });
            let shared = progress.clone();
            let work_blocks = blocks.clone();
            let task = cx.background_executor().spawn(async move {
                cheat_porter::port_cheats(&a, &b, &work_blocks, |done, total| {
                    *shared.lock().expect("progress") = (done, total);
                })
            });
            // Shows how far it has got until it is done.
            let mut task = std::pin::pin!(task);
            loop {
                let tick = cx.background_executor().timer(Duration::from_millis(200));
                match futures_lite_select(&mut task, tick).await {
                    Some(result) => {
                        let _ = this.update(cx, |this, cx| {
                            this.busy = None;
                            this.result = Some((blocks, result));
                            cx.notify();
                        });
                        return;
                    }
                    None => {
                        let (done, total) = *progress.lock().expect("progress");
                        let _ = this.update(cx, |this, cx| {
                            if total > 0 {
                                this.busy = Some(format!("Porting: address {done} of {total}…"));
                                cx.notify();
                            }
                        });
                    }
                }
            }
        })
        .detach();
    }

    /// The output lines with any alternative chosen for an ambiguous line.
    fn lines(&self) -> Vec<cheat_porter::PortedLine> {
        let Some((_, r)) = &self.result else {
            return Vec::new();
        };
        r.lines
            .iter()
            .map(
                |l| match self.chosen.get(&format!("{}:{}", l.block, l.line)) {
                    Some(pick) => cheat_porter::PortedLine {
                        ported: Some(pick.clone()),
                        ..l.clone()
                    },
                    None => l.clone(),
                },
            )
            .collect()
    }

    fn take_cheat_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cheats::ensure_loaded(cx);
        let raw = cheats::lists(cx)
            .iter()
            .flat_map(|l| l.list.cheats.iter())
            .map(|c| format!("{}\n{}", c.name, c.source))
            .collect::<Vec<_>>()
            .join("\n\n");
        if raw.trim().is_empty() {
            output::log(cx, "The running game has no cheat list to take codes from.");
            return;
        }
        self.codes.update(cx, |s, cx| s.set_value(raw, window, cx));
    }

    fn add_to_list(&mut self, cx: &mut Context<Self>) {
        let Some((blocks, _)) = &self.result else {
            return;
        };
        let lines = self.lines();
        let list = blocks
            .iter()
            .enumerate()
            .map(|(i, b)| cheats::Cheat {
                name: if b.name.is_empty() {
                    format!("Ported {}", i + 1)
                } else {
                    b.name.clone()
                },
                enabled: false,
                source: lines
                    .iter()
                    .filter(|l| l.block == i)
                    .map(|l| {
                        l.ported
                            .clone()
                            .unwrap_or_else(|| format!("// {} not found", l.original))
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                ..Default::default()
            })
            .collect();
        cheats::add_cheats(cx, list);
        output::log(
            cx,
            "Added the ported codes to the cheat list (off until you turn them on).",
        );
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, cx| {
                crate::platform::commands::execute("console.cheatManager", window, cx)
            });
        }
    }

    fn side_picker(&self, to: bool, cx: &mut Context<Self>) -> AnyElement {
        let label = if to {
            "To (the version to port them to)"
        } else {
            "From (the version the codes are for)"
        };
        let value = if to { &self.target } else { &self.source };
        let connected = target::is_connected(cx);
        let snaps: Vec<snapshots::Snapshot> = self
            .snapshots
            .iter()
            .filter(|s| s.regions.iter().any(|r| r.space == "ee-ram"))
            .cloned()
            .collect();
        let weak = cx.entity().downgrade();
        let current = value.clone();
        let picker = Button::new(if to { "porter-to" } else { "porter-from" })
            .label(side_label(value))
            .dropdown_caret(true)
            .small()
            .dropdown_menu(move |mut menu, _, _| {
                let set = |side: Side| {
                    let weak = weak.clone();
                    move |_: &gpui_kit::ClickEvent, _: &mut Window, cx: &mut App| {
                        let _ = weak.update(cx, |this, cx| {
                            *this.side_mut(to) = side.clone();
                            cx.notify();
                        });
                    }
                };
                menu = menu.item(
                    PopupMenuItem::new("Choose…")
                        .checked(current == Side::None)
                        .on_click(set(Side::None)),
                );
                if connected {
                    menu = menu.item(
                        PopupMenuItem::new("Memory now (the running game)")
                            .checked(current == Side::Now)
                            .on_click(set(Side::Now)),
                    );
                }
                for s in &snaps {
                    let side = Side::Snapshot(Box::new(s.clone()));
                    menu = menu.item(
                        PopupMenuItem::new(side_label(&side))
                            .checked(current == side)
                            .on_click(set(side.clone())),
                    );
                }
                if let Side::File(_) = &current {
                    menu = menu.item(PopupMenuItem::new(side_label(&current)).checked(true));
                }
                let weak = weak.clone();
                menu.item(PopupMenuItem::new("Dump file…").on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.browse(to, cx));
                }))
            });
        let note = match value {
            Side::None => "EE RAM of this version, at the same moment as the other.".to_owned(),
            other => side_label(other),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(label),
            )
            .child(div().child(picker))
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::description_foreground())
                    .child(note),
            )
            .into_any_element()
    }
}

/// Waits for `task` or `tick`, whichever comes first: Some with the task's result, None on the tick.
async fn futures_lite_select<T: 'static, F: std::future::Future<Output = ()>>(
    task: &mut std::pin::Pin<&mut gpui_kit::Task<T>>,
    tick: F,
) -> Option<T> {
    use std::future::Future;
    use std::task::Poll;
    let mut tick = std::pin::pin!(tick);
    std::future::poll_fn(move |cx| {
        if let Poll::Ready(v) = task.as_mut().poll(cx) {
            return Poll::Ready(Some(v));
        }
        if tick.as_mut().poll(cx).is_ready() {
            return Poll::Ready(None);
        }
        Poll::Pending
    })
    .await
}

/// One side's EE RAM: a dump file, a snapshot's EE RAM, or the running game's memory read in pieces.
async fn read_side(
    side: &Side,
    conn: Option<cdp::Cdp>,
    cx: &mut gpui_kit::AsyncApp,
) -> Result<Vec<u8>, String> {
    match side {
        Side::None => Err("Choose both sides.".into()),
        Side::File(path) => {
            let path = path.clone();
            cx.background_executor()
                .spawn(async move {
                    std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
                })
                .await
        }
        Side::Snapshot(s) => {
            let region = s
                .regions
                .iter()
                .find(|r| r.space == "ee-ram")
                .ok_or("That snapshot holds no EE RAM.")?;
            let path = s.dir.join(&region.file);
            cx.background_executor()
                .spawn(async move {
                    std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
                })
                .await
        }
        Side::Now => {
            let conn = conn.ok_or("Start the game to read its memory now.")?;
            let mut out = vec![0u8; EE_RAM as usize];
            let mut at = 0;
            while at < EE_RAM {
                let request = pb::ReadMemoryRequest {
                    range: Some(pb::AddressRange {
                        space: "ee-ram".into(),
                        address: at,
                        length: CHUNK,
                    }),
                    peek: true,
                };
                let c = conn.clone();
                let reply = cdp::run(async move { c.memory_client().read(request).await })
                    .await?
                    .map_err(|s| cdp::describe(&s))?
                    .into_inner();
                let n = reply.data.len().min(CHUNK as usize);
                out[at as usize..at as usize + n].copy_from_slice(&reply.data[..n]);
                at += CHUNK;
            }
            Ok(out)
        }
    }
}

fn tool(
    id: &'static str,
    glyph: Glyph,
    label: &'static str,
    enabled: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .py(px(2.))
        .rounded(px(3.))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::toolbar_hover()))
        })
        .when(!enabled, |d| d.opacity(0.5))
        .child(icon(glyph, px(14.)))
        .child(label)
}

impl Focusable for CodePorter {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CodePorter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let blocks = self.blocks(cx);
        let line_count: usize = blocks.iter().map(|b| b.lines.len()).sum();
        let connected = target::is_connected(cx);
        let has_codes = !self.codes.read(cx).value().is_empty();
        let ready = self.busy.is_none()
            && self.source != Side::None
            && self.target != Side::None
            && !blocks.is_empty();
        let plural = |n: usize, w: &str| {
            if n == 1 {
                format!("{n} {w}")
            } else {
                format!("{n} {w}s")
            }
        };

        let codes = div()
            .flex()
            .flex_col()
            .w(px(320.))
            .flex_none()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("Codes"),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child(format!(
                                "{}, {}",
                                plural(blocks.len(), "block"),
                                plural(line_count, "line")
                            )),
                    )
                    .when(connected, |d| {
                        d.child(
                            tool("porter-from-list", icons::SPARKLE, "From Cheat List", true)
                                .tooltip(|w, cx| {
                                    Tooltip::new("The running game's cheat lists").build(w, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.take_cheat_list(window, cx)
                                })),
                        )
                    })
                    .child(
                        tool("porter-clear", icons::CLEAR_ALL, "Clear", has_codes).on_click(
                            cx.listener(|this, _, window, cx| {
                                this.codes.update(cx, |s, cx| s.set_value("", window, cx))
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .rounded(px(2.))
                    .border_1()
                    .border_color(theme::input_border())
                    .bg(theme::input_bg())
                    .font_family("Consolas")
                    .child(Textarea::new(&self.codes).appearance(false)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        crate::workbench::parts::primary_button("porter-port", "Port")
                            .when(ready, |d| d.cursor_pointer())
                            .when(!ready, |d| d.opacity(0.5))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if ready {
                                    this.port(cx)
                                }
                            })),
                    )
                    .when_some(self.busy.clone(), |d, b| {
                        d.child(div().text_color(theme::description_foreground()).child(b))
                    }),
            );

        let results: AnyElement = match &self.result {
            None => div()
                .text_color(theme::description_foreground())
                .line_height(gpui_kit::relative(1.5))
                .child(
                    "Take a snapshot in each version at the same place (the same level or menu, with the same things on screen) in the Snapshot Manager, choose them as From and To, paste the codes and Port. The memory of a running game can be either side.",
                )
                .into_any_element(),
            Some((blocks, r)) => {
                let lines = self.lines();
                let found = lines.iter().filter(|l| l.found).count();
                let output_text = cheat_porter::ported_text(blocks, &lines);
                let log = r.log.join("\n");
                let toolbar = div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(format!("{found} of {} lines ported", lines.len()))
                    .child(div().flex_1())
                    .child(
                        tool("porter-log", icons::OUTPUT, if self.show_log { "Results" } else { "Log" }, true)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_log = !this.show_log;
                                cx.notify();
                            })),
                    )
                    .child(tool("porter-copy", icons::COPY, "Copy", true).on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(output_text.clone()));
                        output::log(cx, "Copied the ported codes.");
                    }))
                    .child(
                        tool("porter-add", icons::ADD, "Add to Cheat List", connected)
                            .tooltip(move |w, cx| {
                                Tooltip::new(if connected {
                                    "Into the running game's cheat list"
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
                let body: AnyElement = if self.show_log {
                    div()
                        .id("porter-log-text")
                        .flex_1()
                        .overflow_y_scroll()
                        .p(px(8.))
                        .bg(rgb(0x181818))
                        .font_family("Consolas")
                        .text_size(px(12.))
                        .whitespace_normal()
                        .children(log.lines().map(|l| div().child(l.to_owned())).collect::<Vec<_>>())
                        .into_any_element()
                } else {
                    let mut table = div().id("porter-table").flex().flex_col().flex_1().overflow_y_scroll().child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .px(px(6.))
                            .py(px(4.))
                            .border_b_1()
                            .border_color(rgba(0xffffff1a))
                            .text_color(theme::description_foreground())
                            .child(div().w(px(132.)).flex_none().child("Code"))
                            .child(div().w(px(150.)).flex_none().child("Ported"))
                            .child(div().w(px(40.)).flex_none().child("Sure"))
                            .child(div().flex_1().child("How")),
                    );
                    for (i, l) in lines.iter().enumerate() {
                        if i == 0 || lines[i - 1].block != l.block {
                            table = table.child(
                                div()
                                    .px(px(6.))
                                    .pt(px(8.))
                                    .pb(px(2.))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(if l.name.is_empty() { "Codes".to_owned() } else { l.name.clone() }),
                            );
                        }
                        let key = format!("{}:{}", l.block, l.line);
                        let colour = if !l.found {
                            rgb(0xf48771)
                        } else if l.confidence < 100 {
                            rgb(0xcca700)
                        } else {
                            rgb(0x89d185)
                        };
                        let ported: AnyElement = match (&l.ported, l.found) {
                            (Some(p), true) if !l.candidates.is_empty() => {
                                let mut options: Vec<String> = vec![p.clone()];
                                for c in &l.candidates {
                                    if !options.contains(c) {
                                        options.push(c.clone());
                                    }
                                }
                                let weak = cx.entity().downgrade();
                                let current = p.clone();
                                Button::new(SharedString::from(format!("porter-pick-{key}")))
                                    .label(p.clone())
                                    .dropdown_caret(true)
                                    .xsmall()
                                    .dropdown_menu(move |mut menu, _, _| {
                                        for o in &options {
                                            let (weak, key, o2) = (weak.clone(), key.clone(), o.clone());
                                            menu = menu.item(PopupMenuItem::new(o.clone()).checked(*o == current).on_click(
                                                move |_, _, cx| {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        this.chosen.insert(key.clone(), o2.clone());
                                                        cx.notify();
                                                    });
                                                },
                                            ));
                                        }
                                        menu
                                    })
                                    .into_any_element()
                            }
                            (Some(p), true) => div().child(p.clone()).into_any_element(),
                            _ => div().text_color(theme::description_foreground()).child("not found").into_any_element(),
                        };
                        let how = match &l.note {
                            Some(n) => format!("{} · {n}", l.method),
                            None => l.method.clone(),
                        };
                        table = table.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .px(px(6.))
                                .py(px(2.))
                                .font_family("Consolas")
                                .child(div().w(px(132.)).flex_none().child(l.original.clone()))
                                .child(div().w(px(150.)).flex_none().child(ported))
                                .child(
                                    div()
                                        .w(px(40.))
                                        .flex_none()
                                        .text_color(colour)
                                        .child(if l.found { format!("{}%", l.confidence) } else { String::new() }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .font_family(".SystemUIFont")
                                        .text_color(theme::description_foreground())
                                        .child(how),
                                ),
                        );
                    }
                    table.into_any_element()
                };
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(6.))
                    .child(toolbar)
                    .child(body)
                    .into_any_element()
            }
        };

        div()
            .id("code-porter")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(18.))
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("Code Porter"),
                    )
                    .child(div().text_color(theme::description_foreground()).child(
                        "Moves raw codes from one version of a game to another, by finding each address again in the other version's memory.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(self.side_picker(false, cx))
                    .child(icon(icons::ARROW_RIGHT, px(18.)))
                    .child(self.side_picker(true, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(18.))
                    .child(codes)
                    .child(div().flex().flex_col().flex_1().min_w_0().child(results)),
            )
    }
}
