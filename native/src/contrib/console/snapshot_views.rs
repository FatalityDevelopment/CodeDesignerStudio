//! The Snapshot Manager (`web/src/contrib/console/snapshotManager.tsx`). The manager takes snapshots of the running game (the chosen memory, the screen, the
//! machine's state), lists the game's snapshots with their pictures, restores, renames, deletes and compares them,
//! and reads one address in every snapshot (Address History).

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use gpui_kit::{
    App, AppContext, AsyncApp, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, PromptLevel, Render, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, Window,
    component::Sizable,
    component::input::{Input, InputState},
    component::menu::{DropdownMenu, PopupMenuItem},
    div, img,
    prelude::FluentBuilder,
    px, relative, rgb,
};

use super::{
    cdp,
    memory_diff::Side,
    snapshots::{self, Snapshot},
    target,
};
use crate::{
    base::icons::{self, Glyph, icon},
    platform::dialogs,
    theme,
    workbench::quick_input,
};

pub const SNAPSHOT_MANAGER: &str = "console.snapshotManager";

// ── Shared state ────────────────────────────────────────────────────────────

fn snapshot_folder(cx: &App) -> PathBuf {
    let serial = target::description(cx)
        .and_then(|d| d.game.as_ref())
        .map(|g| g.serial.clone());
    snapshots::game_folder(
        &snapshots::root(crate::contrib::files::folder(cx).as_deref()),
        serial.as_deref(),
    )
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

fn muted(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .text_color(theme::description_foreground())
        .child(text.into())
}

// ── The Snapshot Manager ────────────────────────────────────────────────────

pub struct SnapshotManager {
    focus: FocusHandle,
    name: Entity<InputState>,
    address: Entity<InputState>,
    list: Vec<Snapshot>,
    loaded_from: Option<PathBuf>,
    /// The spaces to keep (by id); empty until the console is known.
    chosen: Vec<String>,
    busy: Option<String>,
    message: Option<(String, bool)>,
    /// Pictures, by snapshot folder.
    pictures: HashMap<PathBuf, Option<Arc<RenderImage>>>,
    /// The first side picked with Compare…, waiting for the second.
    compare_from: Option<Snapshot>,
    history_space: String,
    history: Option<Vec<(String, String, String)>>,
}

impl SnapshotManager {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Snapshot name"));
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("Address (hex)"));
        Self {
            focus: cx.focus_handle(),
            name,
            address,
            list: Vec::new(),
            loaded_from: None,
            chosen: Vec::new(),
            busy: None,
            message: None,
            pictures: HashMap::new(),
            compare_from: None,
            history_space: "ee-ram".into(),
            history: None,
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        let folder = snapshot_folder(cx);
        self.list = snapshots::list(&folder);
        self.loaded_from = Some(folder);
        cx.notify();
    }

    fn picture(&mut self, s: &Snapshot) -> Option<Arc<RenderImage>> {
        self.pictures
            .entry(s.dir.clone())
            .or_insert_with(|| {
                let path = s.dir.join(s.screenshot.as_ref()?);
                let mut rgba = image::open(path).ok()?.thumbnail(160, 120).to_rgba8();
                for px in rgba.as_chunks_mut::<4>().0 {
                    px.swap(0, 2);
                }
                Some(Arc::new(RenderImage::new(smallvec::smallvec![
                    image::Frame::new(rgba)
                ])))
            })
            .clone()
    }

    fn say(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.message = Some((text.into(), error));
        cx.notify();
    }

    fn take(&mut self, cx: &mut Context<Self>) {
        let (Some(cdp), Some(d)) = (target::connection(cx), target::description(cx).cloned())
        else {
            self.say("Start the emulator first.", true, cx);
            return;
        };
        let typed = self.name.read(cx).value().trim().to_owned();
        let name = if typed.is_empty() {
            format!("Snapshot {}", self.list.len() + 1)
        } else {
            typed
        };
        let spaces: Vec<(String, u64)> = snapshots::snapshot_spaces(&d)
            .into_iter()
            .filter(|s| self.chosen.contains(&s.id))
            .map(|s| (s.id, s.size))
            .collect();
        let hello = target::console(cx).and_then(|c| c.hello.clone());
        let game = d.game.as_ref();
        let req = snapshots::TakeRequest {
            folder: snapshot_folder(cx),
            name,
            spaces,
            game: serde_json::json!({
                "console": d.system.as_ref().map(|s| s.id.clone()).unwrap_or_default(),
                "serial": game.map(|g| g.serial.clone()).unwrap_or_default(),
                "title": game.map(|g| g.title.clone()).unwrap_or_default(),
            }),
            emulator: hello.map(|h| format!("{} {}", h.emulator_name, h.emulator_version)),
            save_state: target::has_capability(cx, "state.save"),
        };
        self.busy = Some("Taking the snapshot…".into());
        self.message = None;
        cx.notify();
        let task = cdp::run(snapshots::take(cdp, req));
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(Ok(s)) => {
                        let mb: u64 = s.regions.iter().map(|r| r.length).sum::<u64>() / (1 << 20);
                        this.say(
                            format!(
                                "Took \"{}\": {mb} MB of memory{}{}.",
                                s.name,
                                if s.state.is_some() {
                                    ", the machine state"
                                } else {
                                    ""
                                },
                                if s.screenshot.is_some() {
                                    " and the screen"
                                } else {
                                    ""
                                }
                            ),
                            false,
                            cx,
                        );
                    }
                    Ok(Err(e)) | Err(e) => this.say(e, true, cx),
                }
                this.reload(cx);
            });
        })
        .detach();
    }

    fn restore(&mut self, s: Snapshot, cx: &mut Context<Self>) {
        let (Some(cdp), Some(d)) = (target::connection(cx), target::description(cx)) else {
            self.say("Start the emulator first.", true, cx);
            return;
        };
        let writable: Vec<String> = d
            .spaces
            .iter()
            .filter(|s| s.writable)
            .map(|s| s.id.clone())
            .collect();
        let load_state = target::has_capability(cx, "state.load");
        self.busy = Some(format!("Restoring \"{}\"…", s.name));
        cx.notify();
        let task = cdp::run(snapshots::restore(cdp, s, load_state, writable));
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                match result {
                    Ok(Ok(t)) => this.say(t, false, cx),
                    Ok(Err(e)) | Err(e) => this.say(e, true, cx),
                }
            });
        })
        .detach();
    }

    fn rename(&mut self, s: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        quick_input::prompt_with(
            "Rename the snapshot",
            s.name.clone(),
            move |name, _, cx| {
                if name.trim().is_empty() {
                    return;
                }
                let result = snapshots::update(&s, name.trim().to_owned(), s.notes.clone());
                let _ = weak.update(cx, |this, cx| {
                    if let Err(e) = result {
                        this.say(e, true, cx);
                    }
                    this.reload(cx);
                });
            },
            window,
            cx,
        );
    }

    fn edit_notes(&mut self, s: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        let weak = cx.entity().downgrade();
        quick_input::prompt_with(
            "Notes for this snapshot",
            s.notes.clone().unwrap_or_default(),
            move |notes, _, cx| {
                let result = snapshots::update(&s, s.name.clone(), Some(notes));
                let _ = weak.update(cx, |this, cx| {
                    if let Err(e) = result {
                        this.say(e, true, cx);
                    }
                    this.reload(cx);
                });
            },
            window,
            cx,
        );
    }

    fn delete(&mut self, s: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Delete the snapshot \"{}\"?", s.name),
            Some(&format!("{} is permanently deleted.", s.dir.display())),
            &["Delete", "Cancel"],
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let result = snapshots::delete(&s);
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = result {
                    this.say(e, true, cx);
                }
                this.pictures.remove(&s.dir);
                this.reload(cx);
            });
        })
        .detach();
    }

    fn compare(a: Side, b: Side, space: String, window: &mut Window, cx: &mut App) {
        super::memory_diff::compare(a, b, space, window, cx);
    }

    fn read_history(&mut self, cx: &mut Context<Self>) {
        let text = self
            .address
            .read(cx)
            .value()
            .trim()
            .trim_start_matches("0x")
            .to_owned();
        let Ok(address) = u64::from_str_radix(&text, 16) else {
            self.say("Type an address in hex (00347A50).", true, cx);
            return;
        };
        let rows = snapshots::address_history(&self.list, &self.history_space, address & !3, 4)
            .into_iter()
            .map(|(s, data)| {
                let value = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                (
                    s.name.clone(),
                    snapshots::local_stamp(s.taken),
                    format!("{value:08X}"),
                )
            })
            .collect::<Vec<_>>();
        if rows.is_empty() {
            self.say(
                format!("No snapshot keeps {} at {address:08X}.", self.history_space),
                true,
                cx,
            );
        }
        self.history = Some(rows);
        cx.notify();
    }
}

impl Focusable for SnapshotManager {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SnapshotManager {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.loaded_from.as_ref() != Some(&snapshot_folder(cx)) {
            self.reload(cx);
        }
        let connected = target::is_connected(cx);
        let description = target::description(cx).cloned();
        let spaces = description
            .as_ref()
            .map(snapshots::snapshot_spaces)
            .unwrap_or_default();
        if self.chosen.is_empty()
            && let Some(d) = &description
        {
            self.chosen = snapshots::default_spaces(d);
        }
        let idle = self.busy.is_none();

        // ── Take ──
        let mut chips = div().flex().flex_wrap().gap(px(4.));
        for s in &spaces {
            let id = s.id.clone();
            let on = self.chosen.contains(&id);
            chips = chips.child(
                div()
                    .id(SharedString::from(format!("snap-space-{id}")))
                    .px(px(8.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(if on {
                        theme::focus_border()
                    } else {
                        theme::input_border()
                    })
                    .when(on, |d| d.bg(theme::list_active_selection()))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .child(format!("{} · {} MB", s.name, (s.size / (1 << 20)).max(1)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = this.chosen.iter().position(|c| *c == id) {
                            this.chosen.remove(i);
                        } else {
                            this.chosen.push(id.clone());
                        }
                        cx.notify();
                    })),
            );
        }
        let take = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .border_b_1()
            .border_color(theme::widget_border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().w(px(260.)).child(Input::new(&self.name)))
                    .child(
                        tool(
                            "snap-take",
                            icons::DEVICE_CAMERA,
                            Some("Take Snapshot".into()),
                            connected && idle,
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if connected {
                                this.take(cx)
                            }
                        })),
                    )
                    .child(
                        tool("snap-refresh", icons::REFRESH, None, true, false)
                            .on_click(cx.listener(|this, _, _, cx| this.reload(cx))),
                    )
                    .child(div().flex_1())
                    .when_some(self.busy.clone(), |d, b| d.child(muted(b)))
                    .when(!connected, |d| {
                        d.child(muted("Start the emulator to take or restore a snapshot."))
                    }),
            )
            .when(!spaces.is_empty(), |d| d.child(chips))
            .when_some(self.message.clone(), |d, (text, error)| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(if error {
                            rgb(0xf48771)
                        } else {
                            theme::description_foreground()
                        })
                        .child(text),
                )
            });

        // ── The list ──
        let list: Vec<Snapshot> = self.list.clone();
        let mut rows = div().flex().flex_col().gap(px(8.)).p(px(12.));
        if list.is_empty() {
            rows = rows.child(muted("No snapshots of this game yet."));
        }
        if let Some(from) = &self.compare_from {
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(rgb(0xe8a030))
                    .child(format!(
                        "Comparing from \"{}\": pick the other snapshot's Compare.",
                        from.name
                    ))
                    .child(
                        tool(
                            "snap-compare-cancel",
                            icons::CLOSE,
                            Some("Cancel".into()),
                            true,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.compare_from = None;
                            cx.notify();
                        })),
                    ),
            );
        }
        let default_space = self
            .chosen
            .first()
            .cloned()
            .unwrap_or_else(|| "ee-ram".into());
        for (i, s) in list.iter().enumerate() {
            let picture = self.picture(s);
            let size_mb: u64 = s.regions.iter().map(|r| r.length).sum::<u64>() / (1 << 20);
            let space = s
                .regions
                .first()
                .map(|r| r.space.clone())
                .unwrap_or(default_space.clone());
            let (r, n, del, cmp, now) = (s.clone(), s.clone(), s.clone(), s.clone(), s.clone());
            let restore = s.clone();
            let space_now = space.clone();
            rows = rows.child(
                div()
                    .flex()
                    .gap(px(12.))
                    .p(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme::widget_border())
                    .child(
                        div()
                            .w(px(160.))
                            .h(px(120.))
                            .flex_none()
                            .rounded(px(4.))
                            .overflow_hidden()
                            .bg(rgb(0x111111))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(match picture {
                                Some(p) => img(p).size_full().into_any_element(),
                                None => icon(icons::DEVICE_CAMERA, px(24.))
                                    .text_color(theme::description_foreground())
                                    .into_any_element(),
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child(s.name.clone()),
                            )
                            .child(
                                muted(format!(
                                    "{}{} · {size_mb} MB{}",
                                    snapshots::local_stamp(s.taken),
                                    s.frame.map(|f| format!(" · frame {f}")).unwrap_or_default(),
                                    if s.state.is_some() {
                                        " · machine state"
                                    } else {
                                        ""
                                    }
                                ))
                                .text_size(px(12.)),
                            )
                            .child(
                                muted(
                                    s.regions
                                        .iter()
                                        .map(|r| r.space.clone())
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                )
                                .text_size(px(12.)),
                            )
                            .when_some(s.notes.clone(), |d, n| {
                                d.child(
                                    div().text_size(px(12.)).line_height(relative(1.4)).child(n),
                                )
                            })
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .pt(px(4.))
                                    .child(
                                        tool(
                                            format!("snap-restore-{i}"),
                                            icons::DEBUG_RESTART,
                                            Some("Restore".into()),
                                            connected && idle,
                                            false,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, _, cx| {
                                                if connected {
                                                    this.restore(restore.clone(), cx)
                                                }
                                            }),
                                        ),
                                    )
                                    .child(
                                        tool(
                                            format!("snap-now-{i}"),
                                            icons::DIFF,
                                            Some("Compare with Now".into()),
                                            connected,
                                            false,
                                        )
                                        .on_click(
                                            move |_, window, cx| {
                                                if connected {
                                                    Self::compare(
                                                        Side::Snapshot(
                                                            now.dir.clone(),
                                                            now.name.clone(),
                                                        ),
                                                        Side::Live,
                                                        space_now.clone(),
                                                        window,
                                                        cx,
                                                    )
                                                }
                                            },
                                        ),
                                    )
                                    .child(
                                        tool(
                                            format!("snap-cmp-{i}"),
                                            icons::DIFF,
                                            Some("Compare…".into()),
                                            true,
                                            false,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                match this.compare_from.take() {
                                                    Some(from) if from.dir != cmp.dir => {
                                                        let space = from
                                                            .regions
                                                            .first()
                                                            .map(|r| r.space.clone())
                                                            .unwrap_or_else(|| "ee-ram".into());
                                                        Self::compare(
                                                            Side::Snapshot(
                                                                from.dir.clone(),
                                                                from.name.clone(),
                                                            ),
                                                            Side::Snapshot(
                                                                cmp.dir.clone(),
                                                                cmp.name.clone(),
                                                            ),
                                                            space,
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                    _ => this.compare_from = Some(cmp.clone()),
                                                }
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .children(s.regions.first().cloned().map(|region| {
                                        let dir = s.dir.clone();
                                        tool(
                                            format!("snap-dump-{i}"),
                                            icons::SYMBOL_MISC,
                                            Some("Open in Disassembly".into()),
                                            true,
                                            false,
                                        )
                                        .on_click(move |_, window, cx| {
                                            // The dump disassembles as the CPU that runs that memory (IOP RAM as the IOP).
                                            let like = if region.space.to_lowercase().contains("iop") {
                                                "iop"
                                            } else {
                                                "ee"
                                            };
                                            match super::memory_dump::open(
                                                &dir.join(&region.file),
                                                Some(region.address),
                                                like,
                                                cx,
                                            ) {
                                                Ok(d) => super::disassembly::show(
                                                    &d.id,
                                                    super::memory_dump::start_address(&d),
                                                    window,
                                                    cx,
                                                ),
                                                Err(e) => crate::platform::output::log(
                                                    cx,
                                                    format!("[error] Opening the snapshot's memory: {e}"),
                                                ),
                                            }
                                        })
                                    }))
                                    .child(
                                        tool(
                                            format!("snap-rename-{i}"),
                                            icons::EDIT,
                                            Some("Rename".into()),
                                            true,
                                            false,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.rename(r.clone(), window, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        tool(
                                            format!("snap-notes-{i}"),
                                            icons::NOTE,
                                            Some("Notes".into()),
                                            true,
                                            false,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.edit_notes(n.clone(), window, cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        tool(
                                            format!("snap-delete-{i}"),
                                            icons::TRASH,
                                            None,
                                            true,
                                            false,
                                        )
                                        .on_click(
                                            cx.listener(move |this, _, window, cx| {
                                                this.delete(del.clone(), window, cx)
                                            }),
                                        ),
                                    ),
                            ),
                    ),
            );
        }

        // ── Address History ──
        let weak = cx.entity().downgrade();
        let history_space = self.history_space.clone();
        let space_ids: Vec<String> = {
            let mut ids: Vec<String> = list
                .iter()
                .flat_map(|s| s.regions.iter().map(|r| r.space.clone()))
                .collect();
            ids.sort();
            ids.dedup();
            if ids.is_empty() {
                ids.push("ee-ram".into());
            }
            ids
        };
        let picker = gpui_kit::component::button::Button::new("snap-history-space")
            .label(history_space.clone())
            .dropdown_caret(true)
            .xsmall()
            .dropdown_menu(move |mut menu, _, _| {
                for id in &space_ids {
                    let weak = weak.clone();
                    let id = id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(id.clone())
                            .checked(id == history_space)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.history_space = id.clone();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let mut history = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .p(px(12.))
            .border_t_1()
            .border_color(theme::widget_border())
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child("Address History"),
            )
            .child(
                muted("One address in every snapshot that keeps it, oldest first.")
                    .text_size(px(12.)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(picker)
                    .child(div().w(px(160.)).child(Input::new(&self.address).xsmall()))
                    .child(
                        tool(
                            "snap-history-read",
                            icons::SEARCH,
                            Some("Read".into()),
                            !list.is_empty(),
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.read_history(cx))),
                    ),
            );
        if let Some(rows_h) = &self.history {
            let mut previous: Option<String> = None;
            for (name, when, value) in rows_h {
                let changed = previous.as_ref().is_some_and(|p| p != value);
                previous = Some(value.clone());
                history = history.child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .text_size(px(12.5))
                        .child(
                            div()
                                .w(px(150.))
                                .text_color(theme::description_foreground())
                                .child(when.clone()),
                        )
                        .child(div().flex_1().truncate().child(name.clone()))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .when(changed, |d| d.text_color(rgb(0xe8a030)))
                                .child(value.clone()),
                        ),
                );
            }
        }

        div()
            .id("snapshot-manager")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .bg(theme::editor_bg())
            .child(take)
            .child(rows)
            .child(history)
    }
}
