//! Memory Diff, as Code Designer's (`client/vscode/src/webview/diff-viewer`): a GitHub-style diff of two memory
//! images. Side A and side B are each memory now (read live from the emulator) or a snapshot; the range is compared
//! a 16-byte row at a time, and the rows that changed show as hunks with a few unchanged rows of context around
//! them, red for A and green for B with the changed bytes marked, in one column (unified) or side by side (split),
//! as bytes (with their text) or words. Each hunk header says where it is and how much changed, and expands the
//! unchanged rows hidden above it; a navigator lists the hunks, and a hunk's changed words copy as cheat codes.

use std::{path::PathBuf, sync::Arc};

use gpui_kit::{
    App, AppContext, AsyncApp, ClipboardItem, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window,
    component::Sizable,
    component::input::{Input, InputEvent, InputState},
    component::menu::{DropdownMenu, PopupMenuItem},
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};

use super::{
    cdp::{self, pb},
    snapshots::{self, Snapshot},
    target,
};
use crate::{
    base::{
        icons::{self, Glyph, icon},
        storage,
    },
    theme,
};

pub const MEMORY_DIFF: &str = "console.memoryDiff";

const ROW: u64 = 16;
const HUNKS_PER_PAGE: usize = 20;
/// Rows of a hunk drawn before "Show more" (a hunk can span megabytes).
const ROWS_PER_HUNK: u64 = 64;
/// Rows revealed per click of an expander, as GitHub's 20-line steps.
const EXPAND_STEP: u64 = 20;
const CONTEXTS: [u64; 6] = [0, 1, 3, 5, 10, 20];

// Code Designer's diff colours (GitHub's).
const DEL_BG: u32 = 0xf851_4919;
const DEL_GUTTER: u32 = 0xf851_492e;
const DEL_MARK: u32 = 0xf851_4966;
const DEL_FG: u32 = 0x00f8_5149;
const ADD_BG: u32 = 0x2ea0_4326;
const ADD_GUTTER: u32 = 0x3fb9_5047;
const ADD_MARK: u32 = 0x2ea0_4366;
const ADD_FG: u32 = 0x003f_b950;
const HUNK_BG: u32 = 0x388b_fd1a;
const HUNK_BUTTON: u32 = 0x388b_fd38;

// ── The model ───────────────────────────────────────────────────────────────

/// One side of a comparison.
#[derive(Clone, Debug, PartialEq)]
pub enum Side {
    Live,
    Snapshot(PathBuf, String),
}

impl Side {
    pub fn label(&self) -> String {
        match self {
            Side::Live => "Memory now".into(),
            Side::Snapshot(_, name) => name.clone(),
        }
    }
}

/// Rows that changed in a row (`start..end`), and how many bytes in them.
pub type Run = (u64, u64, u64);

/// A comparison's result: both images, and the changed rows.
pub struct Diff {
    pub base: u64,
    pub a: Arc<Vec<u8>>,
    pub b: Arc<Vec<u8>>,
    pub label_a: String,
    pub label_b: String,
    pub space: String,
    /// The console the memory is from, whose raw codes Codes copies.
    pub console: String,
    pub min_row: u64,
    pub max_row: u64,
    pub runs: Vec<Run>,
    pub changed_rows: u64,
    pub changed_bytes: u64,
    pub sizes_differ: Option<(usize, usize)>,
}

/// The rows that changed between `a` and `b` in rows `min_row..max_row`, as runs.
pub fn changed_runs(a: &[u8], b: &[u8], min_row: u64, max_row: u64) -> Vec<Run> {
    let mut runs: Vec<Run> = Vec::new();
    for row in min_row..max_row {
        let at = (row * ROW) as usize;
        let end = (at + ROW as usize).min(a.len()).min(b.len());
        if at >= end {
            break;
        }
        let diff = a[at..end]
            .iter()
            .zip(&b[at..end])
            .filter(|(x, y)| x != y)
            .count() as u64;
        if diff == 0 {
            continue;
        }
        match runs.last_mut() {
            Some(r) if r.1 == row => {
                r.1 = row + 1;
                r.2 += diff;
            }
            _ => runs.push((row, row + 1, diff)),
        }
    }
    runs
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hunk {
    pub start: u64,
    pub end: u64,
    pub changed_rows: u64,
    pub changed_bytes: u64,
    /// Unchanged rows between the previous hunk (or the range's start) and this one.
    pub gap_before: u64,
    /// Where the previous hunk ends (the range's start for the first), for "expand down" from it.
    pub prev_end: u64,
    pub has_prev: bool,
}

/// Runs widened by `context` rows each way (and the rows the user revealed), merged where they touch.
pub fn hunks(
    runs: &[Run],
    context: u64,
    revealed: &[(u64, u64)],
    min_row: u64,
    max_row: u64,
) -> Vec<Hunk> {
    let mut iv: Vec<(u64, u64, u64, u64)> = runs
        .iter()
        .map(|(s, e, bytes)| {
            (
                s.saturating_sub(context).max(min_row),
                (e + context).min(max_row),
                e - s,
                *bytes,
            )
        })
        .collect();
    for (s, e) in revealed {
        iv.push(((*s).max(min_row), (*e).min(max_row), 0, 0));
    }
    iv.sort_by_key(|x| x.0);
    let mut merged: Vec<Hunk> = Vec::new();
    for (s, e, rows, bytes) in iv {
        if e <= s {
            continue;
        }
        match merged.last_mut() {
            Some(last) if s <= last.end => {
                last.end = last.end.max(e);
                last.changed_rows += rows;
                last.changed_bytes += bytes;
            }
            _ => merged.push(Hunk {
                start: s,
                end: e,
                changed_rows: rows,
                changed_bytes: bytes,
                gap_before: 0,
                prev_end: 0,
                has_prev: false,
            }),
        }
    }
    // Revealed rows that no longer touch a change are dropped.
    let mut out: Vec<Hunk> = merged.into_iter().filter(|h| h.changed_rows > 0).collect();
    for i in 0..out.len() {
        let prev_end = if i > 0 { out[i - 1].end } else { min_row };
        out[i].has_prev = i > 0;
        out[i].prev_end = prev_end;
        out[i].gap_before = out[i].start - prev_end;
    }
    out
}

/// Five diffstat blocks, as GitHub's: the share of the range that changed, half red, half green.
pub fn diffstat(changed_rows: u64, total_rows: u64) -> [u8; 5] {
    let total = total_rows.max(1);
    let filled = if changed_rows == 0 {
        0
    } else {
        ((changed_rows as f64 / total as f64 * 5.).round() as u64).clamp(2, 5)
    };
    let del = filled.div_ceil(2);
    std::array::from_fn(|i| {
        let i = i as u64;
        if i < del {
            1
        } else if i < filled {
            2
        } else {
            0
        }
    })
}

/// A hunk's changed words as raw codes writing B's values (`2AAAAAAA VVVVVVVV`).
pub fn hunk_codes(d: &Diff, h: &Hunk) -> Vec<String> {
    let mut out = Vec::new();
    for row in h.start..h.end {
        for w in 0..ROW / 4 {
            let at = (row * ROW + w * 4) as usize;
            if at + 4 > d.a.len() || at + 4 > d.b.len() || d.a[at..at + 4] == d.b[at..at + 4] {
                continue;
            }
            if let Some(codes) = super::consoles::write_codes(
                &d.console,
                &d.space,
                d.base + at as u64,
                &d.b[at..at + 4],
            ) {
                out.extend(codes);
            }
        }
    }
    out
}

// ── The request (set by the Snapshot Manager's Compare buttons) ─────────────

#[derive(Default)]
pub struct DiffRequest {
    pub a: Option<Side>,
    pub b: Option<Side>,
    pub space: String,
    /// Bumped by each new request, so the editor compares again.
    pub serial: u64,
}

impl Global for DiffRequest {}

/// Opens Memory Diff comparing `a` with `b` in `space`.
pub fn compare(a: Side, b: Side, space: String, window: &mut Window, cx: &mut App) {
    let req = cx.default_global::<DiffRequest>();
    req.a = Some(a);
    req.b = Some(b);
    req.space = space;
    req.serial += 1;
    let input = crate::platform::contributions::EditorInput {
        type_id: MEMORY_DIFF,
        resource: MEMORY_DIFF.into(),
        title: "Memory Diff".into(),
        icon: icons::DIFF,
        description: None,
    };
    crate::workbench::editors::open_editor(input, true, window, cx);
    cx.refresh_windows();
}

// ── The editor ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum View {
    Bytes,
    Words,
}

#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Unified,
    Split,
}

pub struct MemoryDiff {
    focus: FocusHandle,
    scroll: ScrollHandle,
    a: Option<Side>,
    b: Option<Side>,
    space: String,
    start: Entity<InputState>,
    end: Entity<InputState>,
    jump: Entity<InputState>,
    seen: u64,
    busy: bool,
    status: Option<(String, bool)>,
    diff: Option<Diff>,
    view: View,
    layout: Layout,
    context: u64,
    revealed: Vec<(u64, u64)>,
    /// Rows shown per hunk beyond the first ROWS_PER_HUNK, by hunk start.
    more: std::collections::HashMap<u64, u64>,
    page: usize,
    _subscription: gpui_kit::Subscription,
}

impl MemoryDiff {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |p: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(p))
        };
        let start = input("start", window, cx);
        let end = input("end", window, cx);
        let jump = input("Jump to address…", window, cx);
        let subscription = cx.subscribe(&jump, |this, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                let text = input
                    .read(cx)
                    .value()
                    .trim()
                    .trim_start_matches("0x")
                    .to_owned();
                this.jump_to(&text, cx);
            }
        });
        let saved = storage::get("memoryDiff").unwrap_or_default();
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            a: None,
            b: None,
            space: "ee-ram".into(),
            start,
            end,
            jump,
            seen: 0,
            busy: false,
            status: None,
            diff: None,
            view: if saved["view"] == "words" {
                View::Words
            } else {
                View::Bytes
            },
            layout: if saved["layout"] == "split" {
                Layout::Split
            } else {
                Layout::Unified
            },
            context: saved["context"].as_u64().unwrap_or(3),
            revealed: Vec::new(),
            more: Default::default(),
            page: 0,
            _subscription: subscription,
        }
    }

    fn save(&self) {
        storage::set(
            "memoryDiff",
            serde_json::json!({
                "view": if self.view == View::Words { "words" } else { "bytes" },
                "layout": if self.layout == Layout::Split { "split" } else { "unified" },
                "context": self.context,
            }),
        );
    }

    fn snapshot_folder(cx: &App) -> PathBuf {
        let serial = target::description(cx)
            .and_then(|d| d.game.as_ref())
            .map(|g| g.serial.clone());
        snapshots::game_folder(
            &snapshots::root(crate::contrib::files::folder(cx).as_deref()),
            serial.as_deref(),
        )
    }

    fn snapshots(cx: &App) -> Vec<Snapshot> {
        snapshots::list(&Self::snapshot_folder(cx))
    }

    fn compare(&mut self, cx: &mut Context<Self>) {
        let (Some(a), Some(b)) = (self.a.clone(), self.b.clone()) else {
            self.status = Some(("Choose side A and side B.".into(), true));
            cx.notify();
            return;
        };
        let space = self.space.clone();
        let size = target::description(cx)
            .and_then(|d| d.spaces.iter().find(|s| s.id == space).map(|s| s.size))
            .unwrap_or(32 << 20);
        let parse = |input: &Entity<InputState>| {
            let t = input
                .read(cx)
                .value()
                .trim()
                .trim_start_matches("0x")
                .to_owned();
            (!t.is_empty())
                .then(|| u64::from_str_radix(&t, 16).ok())
                .flatten()
        };
        let (range_start, range_end) = (parse(&self.start), parse(&self.end));
        let cdp = target::connection(cx);
        self.busy = true;
        self.status = None;
        cx.notify();
        let load = move |side: Side, cdp: Option<cdp::Cdp>, space: String| async move {
            match side {
                Side::Snapshot(dir, _) => {
                    let text = std::fs::read_to_string(dir.join("snapshot.json"))
                        .map_err(|e| e.to_string())?;
                    let s = snapshots::parse(&dir, &text)?;
                    snapshots::region_bytes(&s, &space)
                        .ok_or_else(|| format!("\"{}\" did not keep {space}.", s.name))
                }
                Side::Live => {
                    let cdp = cdp.ok_or("Start the emulator to compare with memory now.")?;
                    let mut out = Vec::with_capacity(size as usize);
                    let chunk = 8u64 << 20;
                    let mut at = 0;
                    while at < size {
                        let length = chunk.min(size - at);
                        let mut data = cdp
                            .memory_client()
                            .read(pb::ReadMemoryRequest {
                                range: Some(pb::AddressRange {
                                    space: space.clone(),
                                    address: at,
                                    length,
                                }),
                                peek: true,
                            })
                            .await
                            .map_err(|s| cdp::describe(&s))?
                            .into_inner()
                            .data;
                        data.resize(length as usize, 0);
                        out.extend(data);
                        at += length;
                    }
                    Ok::<_, String>((0, out))
                }
            }
        };
        let (label_a, label_b) = (a.label(), b.label());
        let console = super::cheats::console_id(cx);
        let task = cdp::run(async move {
            let (base, bytes_a) = load(a, cdp.clone(), space.clone()).await?;
            let (_, bytes_b) = load(b, cdp, space.clone()).await?;
            let len = bytes_a.len().min(bytes_b.len()) as u64;
            let min_row = range_start
                .map(|s| s.saturating_sub(base) / ROW)
                .unwrap_or(0);
            let max_row = range_end
                .map(|e| e.saturating_sub(base).div_ceil(ROW))
                .unwrap_or(len.div_ceil(ROW))
                .min(len.div_ceil(ROW));
            if max_row <= min_row {
                return Err("The range's end must be past its start (hex).".to_owned());
            }
            let runs = changed_runs(&bytes_a, &bytes_b, min_row, max_row);
            Ok::<_, String>(Diff {
                base,
                changed_rows: runs.iter().map(|r| r.1 - r.0).sum(),
                changed_bytes: runs.iter().map(|r| r.2).sum(),
                runs,
                sizes_differ: (bytes_a.len() != bytes_b.len())
                    .then_some((bytes_a.len(), bytes_b.len())),
                a: Arc::new(bytes_a),
                b: Arc::new(bytes_b),
                label_a,
                label_b,
                space,
                console,
                min_row,
                max_row,
            })
        });
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(Ok(d)) => {
                        this.diff = Some(d);
                        this.revealed.clear();
                        this.more.clear();
                        this.page = 0;
                    }
                    Ok(Err(e)) | Err(e) => this.status = Some((e, true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn current_hunks(&self) -> Vec<Hunk> {
        self.diff
            .as_ref()
            .map(|d| hunks(&d.runs, self.context, &self.revealed, d.min_row, d.max_row))
            .unwrap_or_default()
    }

    fn jump_to(&mut self, text: &str, cx: &mut Context<Self>) {
        let (Ok(address), Some(d)) = (u64::from_str_radix(text, 16), self.diff.as_ref()) else {
            return;
        };
        let row = address.saturating_sub(d.base) / ROW;
        let hs = self.current_hunks();
        match hs.iter().position(|h| row < h.end) {
            Some(i) => {
                self.page = i / HUNKS_PER_PAGE;
                self.status = Some((
                    format!(
                        "Hunk {} of {}: {:08X}",
                        i + 1,
                        hs.len(),
                        d.base + hs[i].start * ROW
                    ),
                    false,
                ));
            }
            None => self.status = Some((format!("No change at or after {address:08X}."), true)),
        }
        cx.notify();
    }

    fn reveal(&mut self, start: u64, end: u64, cx: &mut Context<Self>) {
        self.revealed.push((start, end));
        cx.notify();
    }
}

impl Focusable for MemoryDiff {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    glyph: Option<Glyph>,
    enabled: bool,
    primary: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(gpui_kit::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(24.))
        .px(px(8.))
        .rounded(px(4.))
        .text_size(px(12.))
        .when(primary, |d| {
            d.bg(theme::button_bg()).text_color(theme::button_fg())
        })
        .when(!primary, |d| {
            d.border_1()
                .border_color(theme::widget_border())
                .bg(theme::input_bg())
        })
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.opacity(0.9)))
        .when_some(glyph, |d, g| {
            d.child(icon(g, px(13.)).when(primary, |i| i.text_color(theme::button_fg())))
        })
        .child(label.into())
}

fn side_tag(text: &'static str, a: bool) -> gpui_kit::Div {
    div()
        .size(px(18.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .text_size(px(10.))
        .font_weight(gpui_kit::FontWeight::BOLD)
        .bg(rgba(if a { DEL_GUTTER } else { ADD_GUTTER }))
        .text_color(rgb(if a { DEL_FG } else { ADD_FG }))
        .child(text)
}

/// A row's cells: bytes (a gap after the eighth) or little-endian words, the ones that differ from the other side
/// marked; and the bytes as text.
fn cells(
    mine: &[u8],
    other: &[u8],
    view: View,
    mark: u32,
) -> (gpui_kit::Div, Option<gpui_kit::Div>) {
    let mut hex = div().flex();
    let mut text = div().flex();
    match view {
        View::Bytes => {
            for (i, b) in mine.iter().enumerate() {
                let changed = other.get(i) != Some(b);
                hex = hex.child(
                    div()
                        .px(px(2.))
                        .when(i == 8, |d| d.ml(px(8.)))
                        .when(changed, |d| d.bg(rgba(mark)).rounded(px(2.)))
                        .child(format!("{b:02X}")),
                );
                let c = if (0x20..0x7f).contains(b) {
                    *b as char
                } else {
                    '.'
                };
                text = text.child(
                    div()
                        .when(changed, |d| d.bg(rgba(mark)))
                        .child(c.to_string()),
                );
            }
            (hex, Some(text))
        }
        View::Words => {
            for (w, chunk) in mine.chunks(4).enumerate() {
                let changed = other.get(w * 4..w * 4 + chunk.len()) != Some(chunk);
                let mut bytes = [0u8; 4];
                bytes[..chunk.len()].copy_from_slice(chunk);
                hex = hex.child(
                    div()
                        .px(px(4.))
                        .when(changed, |d| d.bg(rgba(mark)).rounded(px(2.)))
                        .child(format!("{:08X}", u32::from_le_bytes(bytes))),
                );
            }
            (hex, None)
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Context,
    Removed,
    Added,
}

fn line(address: u64, kind: Kind, mine: &[u8], other: &[u8], view: View) -> gpui_kit::Div {
    let (bg, gutter, mark, sign, fg) = match kind {
        Kind::Context => (0, 0, 0, "", theme::description_foreground()),
        Kind::Removed => (DEL_BG, DEL_GUTTER, DEL_MARK, "−", rgb(DEL_FG)),
        Kind::Added => (ADD_BG, ADD_GUTTER, ADD_MARK, "+", rgb(ADD_FG)),
    };
    let (hex, text) = cells(mine, other, view, mark);
    div()
        .flex()
        .h(px(20.))
        .when(kind != Kind::Context, |d| d.bg(rgba(bg)))
        .child(
            div()
                .w(px(78.))
                .flex_none()
                .px(px(6.))
                .text_color(if kind == Kind::Context {
                    theme::description_foreground()
                } else {
                    theme::foreground()
                })
                .when(kind != Kind::Context, |d| d.bg(rgba(gutter)))
                .child(format!("{address:08X}")),
        )
        .child(
            div()
                .w(px(16.))
                .flex_none()
                .flex()
                .justify_center()
                .text_color(fg)
                .when(kind != Kind::Context, |d| d.bg(rgba(gutter)))
                .child(sign),
        )
        .child(div().px(px(6.)).flex_none().child(hex))
        .when_some(text, |d, t| {
            d.child(
                div()
                    .px(px(10.))
                    .text_color(theme::description_foreground())
                    .child(t),
            )
        })
}

impl Render for MemoryDiff {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A Compare from the Snapshot Manager.
        let req = cx.default_global::<DiffRequest>();
        if req.serial != self.seen {
            self.seen = req.serial;
            self.a = req.a.clone();
            self.b = req.b.clone();
            if !req.space.is_empty() {
                self.space = req.space.clone();
            }
            self.compare(cx);
        }
        let connected = target::is_connected(cx);
        let snaps = Self::snapshots(cx);

        // ── Compare bar ──
        let side_picker =
            |id: &'static str, current: Option<Side>, is_a: bool, cx: &mut Context<Self>| {
                let weak = cx.entity().downgrade();
                let snaps = snaps.clone();
                gpui_kit::component::button::Button::new(id)
                    .label(current.as_ref().map(|s| s.label()).unwrap_or_else(|| {
                        if is_a {
                            "— select base —".into()
                        } else {
                            "— select compare —".into()
                        }
                    }))
                    .dropdown_caret(true)
                    .xsmall()
                    .dropdown_menu(move |mut menu, _, _| {
                        let mut options = vec![(
                            Side::Live,
                            format!(
                                "Memory now{}",
                                if connected { "" } else { " (not connected)" }
                            ),
                        )];
                        options.extend(snaps.iter().map(|s| {
                            (
                                Side::Snapshot(s.dir.clone(), s.name.clone()),
                                format!("{} · {}", s.name, snapshots::local_stamp(s.taken)),
                            )
                        }));
                        for (side, label) in options {
                            let weak = weak.clone();
                            let checked = current.as_ref() == Some(&side);
                            menu = menu.item(PopupMenuItem::new(label).checked(checked).on_click(
                                move |_, _, cx| {
                                    let side = side.clone();
                                    let _ = weak.update(cx, |this, cx| {
                                        if is_a {
                                            this.a = Some(side);
                                        } else {
                                            this.b = Some(side);
                                        }
                                        cx.notify();
                                    });
                                },
                            ));
                        }
                        menu
                    })
            };
        let picker_a = side_picker("dv-a", self.a.clone(), true, cx);
        let picker_b = side_picker("dv-b", self.b.clone(), false, cx);
        let weak = cx.entity().downgrade();
        let space = self.space.clone();
        let mut space_ids: Vec<String> = snaps
            .iter()
            .flat_map(|s| s.regions.iter().map(|r| r.space.clone()))
            .collect();
        if let Some(d) = target::description(cx) {
            space_ids.extend(snapshots::snapshot_spaces(d).into_iter().map(|s| s.id));
        }
        space_ids.sort();
        space_ids.dedup();
        let space_picker = gpui_kit::component::button::Button::new("dv-space")
            .label(space.clone())
            .dropdown_caret(true)
            .xsmall()
            .dropdown_menu(move |mut menu, _, _| {
                for id in &space_ids {
                    let weak = weak.clone();
                    let id = id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(id.clone())
                            .checked(id == space)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.space = id.clone();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let can_compare = self.a.is_some() && self.b.is_some() && !self.busy;
        let uses_live = self.a == Some(Side::Live) || self.b == Some(Side::Live);
        let compare_bar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .mx(px(12.))
            .mt(px(10.))
            .px(px(10.))
            .py(px(8.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme::widget_border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(side_tag("A", true))
                    .child(picker_a),
            )
            .child(
                button("dv-swap", "⇄", None, true, false).on_click(cx.listener(
                    |this, _, _, cx| {
                        std::mem::swap(&mut this.a, &mut this.b);
                        cx.notify();
                    },
                )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(side_tag("B", false))
                    .child(picker_b),
            )
            .child(space_picker)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme::description_foreground())
                            .child("RANGE"),
                    )
                    .child(div().w(px(90.)).child(Input::new(&self.start).xsmall()))
                    .child("–")
                    .child(div().w(px(90.)).child(Input::new(&self.end).xsmall())),
            )
            .child(
                button(
                    "dv-compare",
                    if self.busy {
                        "Comparing…"
                    } else if uses_live && self.diff.is_some() {
                        "↻ Refresh"
                    } else {
                        "Compare"
                    },
                    None,
                    can_compare,
                    true,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if can_compare {
                        this.compare(cx)
                    }
                })),
            );

        let mut out = div()
            .id("memory-diff")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::editor_bg())
            .font_family(theme::UI_FONT)
            .text_size(px(12.))
            .child(compare_bar);
        if let Some((text, error)) = &self.status {
            out = out.child(
                div()
                    .mx(px(12.))
                    .mt(px(6.))
                    .text_color(if *error {
                        rgb(0xf48771)
                    } else {
                        theme::description_foreground()
                    })
                    .child(text.clone()),
            );
        }
        let Some(d) = &self.diff else {
            return out
                .child(
                    div()
                        .p(px(16.))
                        .text_color(theme::description_foreground())
                        .child(
                            "Choose side A and side B (memory now, or a snapshot), then Compare.",
                        ),
                )
                .into_any_element();
        };

        // ── Results toolbar ──
        let all = self.current_hunks();
        let pages = all.len().div_ceil(HUNKS_PER_PAGE).max(1);
        let page = self.page.min(pages - 1);
        let view = self.view;
        let layout = self.layout;
        let weak = cx.entity().downgrade();
        let context = self.context;
        let context_picker = gpui_kit::component::button::Button::new("dv-context")
            .label(format!("{context} context"))
            .dropdown_caret(true)
            .xsmall()
            .dropdown_menu(move |mut menu, _, _| {
                for n in CONTEXTS {
                    let weak = weak.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{n} context"))
                            .checked(n == context)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.context = n;
                                    this.save();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let seg_item = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .px(px(10.))
                .h(px(22.))
                .flex()
                .items_center()
                .cursor_pointer()
                .when(on, |d| {
                    d.bg(theme::button_bg()).text_color(theme::button_fg())
                })
                .when(!on, |d| d.hover(|s| s.bg(theme::toolbar_hover())))
                .child(label)
        };
        let seg = || {
            div()
                .flex()
                .rounded(px(4.))
                .border_1()
                .border_color(theme::widget_border())
                .overflow_hidden()
        };
        let views = seg()
            .child(
                seg_item("dv-bytes", "Bytes", view == View::Bytes).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.view = View::Bytes;
                        this.save();
                        cx.notify();
                    },
                )),
            )
            .child(
                seg_item("dv-words", "Words", view == View::Words).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.view = View::Words;
                        this.save();
                        cx.notify();
                    },
                )),
            );
        let layouts = seg()
            .child(
                seg_item("dv-unified", "Unified", layout == Layout::Unified).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.layout = Layout::Unified;
                        this.save();
                        cx.notify();
                    },
                )),
            )
            .child(
                seg_item("dv-split", "Split", layout == Layout::Split).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.layout = Layout::Split;
                        this.save();
                        cx.notify();
                    },
                )),
            );
        let bold = |t: String| {
            div()
                .text_color(theme::foreground())
                .font_weight(gpui_kit::FontWeight::BOLD)
                .child(t)
        };
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .pt(px(10.))
            .pb(px(8.))
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .text_color(theme::description_foreground())
                    .child("Showing")
                    .child(bold(fmt(d.changed_rows)))
                    .child(format!(
                        "changed row{} with",
                        if d.changed_rows == 1 { "" } else { "s" }
                    ))
                    .child(bold(fmt(d.changed_bytes)))
                    .child(format!(
                        "changed byte{} in",
                        if d.changed_bytes == 1 { "" } else { "s" }
                    ))
                    .child(bold(fmt(all.len() as u64)))
                    .child(format!("hunk{}", if all.len() == 1 { "" } else { "s" })),
            )
            .child(div().flex_1())
            .child(div().w(px(150.)).child(Input::new(&self.jump).xsmall()))
            .child(views)
            .child(layouts)
            .child(context_picker);

        // ── Navigator ──
        let shown: Vec<Hunk> = all
            .iter()
            .skip(page * HUNKS_PER_PAGE)
            .take(HUNKS_PER_PAGE)
            .cloned()
            .collect();
        let mut nav = div()
            .w(px(170.))
            .flex_none()
            .flex()
            .flex_col()
            .p(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme::widget_border())
            .child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(11.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme::description_foreground())
                    .child("CHANGES"),
            );
        if all.is_empty() {
            nav = nav.child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_color(theme::description_foreground())
                    .child("No differences"),
            );
        }
        for (i, h) in shown.iter().enumerate() {
            let index = page * HUNKS_PER_PAGE + i;
            nav = nav.child(
                div()
                    .id(SharedString::from(format!("dv-nav-{index}")))
                    .flex()
                    .justify_between()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::toolbar_hover()))
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_color(rgb(0x9cdcfe))
                            .child(format!("{:08X}", d.base + h.start * ROW)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme::description_foreground())
                            .child(format!("{} B", fmt(h.changed_bytes))),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.scroll.scroll_to_item(i + 1);
                        cx.notify();
                    })),
            );
        }
        if pages > 1 {
            nav = nav.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .pt(px(6.))
                    .text_size(px(11.))
                    .child(button("dv-page-prev", "‹", None, page > 0, false).on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.page = page.saturating_sub(1);
                            cx.notify();
                        }),
                    ))
                    .child(format!("{} / {pages}", page + 1))
                    .child(
                        button("dv-page-next", "›", None, page + 1 < pages, false).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.page = (page + 1).min(pages - 1);
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }

        // ── The diff ──
        let stat = diffstat(d.changed_rows, d.max_row - d.min_row);
        let mut blocks = div().flex().gap(px(1.));
        for b in stat {
            blocks = blocks.child(div().size(px(8.)).rounded(px(1.)).bg(match b {
                1 => rgb(DEL_FG).into(),
                2 => rgb(ADD_FG).into(),
                _ => gpui_kit::hsla(0., 0., 1., 0.15),
            }));
        }
        let file_head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .py(px(7.))
            .border_b_1()
            .border_color(theme::widget_border())
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(d.space.to_uppercase()),
            )
            .child(
                div()
                    .text_color(theme::description_foreground())
                    .font_family(theme::MONO_FONT)
                    .child(format!(
                        "{:08X}–{:08X}",
                        d.base + d.min_row * ROW,
                        d.base + d.max_row * ROW
                    )),
            )
            .child(
                div()
                    .text_color(rgb(DEL_FG))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(format!("−{}", fmt(d.changed_bytes))),
            )
            .child(
                div()
                    .text_color(rgb(ADD_FG))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(format!("+{}", fmt(d.changed_bytes))),
            )
            .child(blocks)
            .child(div().flex_1())
            .child(side_tag("A", true))
            .child(d.label_a.clone())
            .child(div().text_color(theme::description_foreground()).child("→"))
            .child(side_tag("B", false))
            .child(d.label_b.clone());
        let mut file = div()
            .id("dv-file")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .rounded(px(6.))
            .border_1()
            .border_color(theme::widget_border())
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(file_head);
        if let Some((la, lb)) = d.sizes_differ {
            file = file.child(
                div()
                    .px(px(10.))
                    .py(px(5.))
                    .text_size(px(11.))
                    .text_color(rgb(0xcca700))
                    .child(format!(
                        "Sizes differ (A {} B, B {} B): compared the common part.",
                        fmt(la as u64),
                        fmt(lb as u64)
                    )),
            );
        }
        if all.is_empty() {
            file = file.child(
                div()
                    .p(px(24.))
                    .flex()
                    .justify_center()
                    .text_color(theme::description_foreground())
                    .child("No differences in this range."),
            );
        }
        let row_of = |data: &Arc<Vec<u8>>, row: u64| -> Vec<u8> {
            let at = (row * ROW) as usize;
            data.get(at..(at + ROW as usize).min(data.len()))
                .map(<[u8]>::to_vec)
                .unwrap_or_default()
        };
        for h in &shown {
            let limit = ROWS_PER_HUNK + self.more.get(&h.start).copied().unwrap_or(0);
            let shown_end = h.end.min(h.start + limit);
            let header = format!(
                "@@ {:08X}–{:08X} @@  {} changed row{}, {} byte{}",
                d.base + h.start * ROW,
                d.base + h.end * ROW - 1,
                fmt(h.changed_rows),
                if h.changed_rows == 1 { "" } else { "s" },
                fmt(h.changed_bytes),
                if h.changed_bytes == 1 { "" } else { "s" }
            );
            let expand = |id: String, label: &'static str| {
                div()
                    .id(SharedString::from(id))
                    .px(px(6.))
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .bg(rgba(HUNK_BUTTON))
                    .hover(|s| s.bg(theme::button_bg()))
                    .child(label)
            };
            let (start, prev_end, gap) = (h.start, h.prev_end, h.gap_before);
            let mut expanders = div()
                .w(px(94.))
                .flex_none()
                .flex()
                .justify_center()
                .gap(px(1.));
            if gap > 0 {
                if gap <= EXPAND_STEP {
                    expanders = expanders.child(expand(format!("dv-all-{start}"), "↕").on_click(
                        cx.listener(move |this, _, _, cx| this.reveal(start - gap, start, cx)),
                    ));
                } else {
                    if h.has_prev {
                        expanders =
                            expanders.child(expand(format!("dv-down-{start}"), "↓").on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.reveal(prev_end, prev_end + EXPAND_STEP, cx)
                                }),
                            ));
                    }
                    expanders = expanders.child(expand(format!("dv-up-{start}"), "↑").on_click(
                        cx.listener(move |this, _, _, cx| {
                            this.reveal(start - EXPAND_STEP, start, cx)
                        }),
                    ));
                }
            }
            let codes = hunk_codes(d, h).join("\n");
            let go_space = d.space.clone();
            let go_address = d.base + h.start * ROW;
            let mut table = div()
                .flex()
                .flex_col()
                .font_family(theme::MONO_FONT)
                .text_size(px(12.5))
                .border_b_1()
                .border_color(theme::widget_border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(26.))
                        .bg(rgba(HUNK_BG))
                        .text_color(theme::description_foreground())
                        .child(expanders)
                        .child(div().px(px(6.)).child(header))
                        .when(gap > 0, |d| {
                            d.child(div().px(px(6.)).text_size(px(11.)).child(format!(
                                "{} unchanged row{} hidden",
                                fmt(gap),
                                if gap == 1 { "" } else { "s" }
                            )))
                        })
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex()
                                .gap(px(4.))
                                .pr(px(6.))
                                .font_family(theme::UI_FONT)
                                .child(
                                    button(
                                        format!("dv-codes-{start}"),
                                        "Codes",
                                        Some(icons::COPY),
                                        !codes.is_empty(),
                                        false,
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                codes.clone(),
                                            ))
                                        },
                                    ),
                                )
                                .child(
                                    button(
                                        format!("dv-memory-{start}"),
                                        "Memory",
                                        Some(icons::ARROW_RIGHT),
                                        true,
                                        false,
                                    )
                                    .on_click(
                                        move |_, window, cx| {
                                            super::memory::show(
                                                go_space.clone(),
                                                go_address,
                                                window,
                                                cx,
                                            )
                                        },
                                    ),
                                ),
                        ),
                );
            // Rows: unchanged ones as context; a run of changed rows as A's rows then B's (unified), or side by side.
            let mut changed: Vec<u64> = Vec::new();
            let flush = |table: gpui_kit::Div, changed: &mut Vec<u64>| -> gpui_kit::Div {
                let mut table = table;
                if layout == Layout::Unified {
                    for r in changed.iter() {
                        table = table.child(line(
                            d.base + r * ROW,
                            Kind::Removed,
                            &row_of(&d.a, *r),
                            &row_of(&d.b, *r),
                            view,
                        ));
                    }
                    for r in changed.iter() {
                        table = table.child(line(
                            d.base + r * ROW,
                            Kind::Added,
                            &row_of(&d.b, *r),
                            &row_of(&d.a, *r),
                            view,
                        ));
                    }
                } else {
                    for r in changed.iter() {
                        table = table.child(
                            div()
                                .flex()
                                .child(div().flex_1().min_w_0().overflow_hidden().child(line(
                                    d.base + r * ROW,
                                    Kind::Removed,
                                    &row_of(&d.a, *r),
                                    &row_of(&d.b, *r),
                                    view,
                                )))
                                .child(div().w(px(1.)).bg(theme::widget_border()))
                                .child(div().flex_1().min_w_0().overflow_hidden().child(line(
                                    d.base + r * ROW,
                                    Kind::Added,
                                    &row_of(&d.b, *r),
                                    &row_of(&d.a, *r),
                                    view,
                                ))),
                        );
                    }
                }
                changed.clear();
                table
            };
            for r in h.start..shown_end {
                let (a, b) = (row_of(&d.a, r), row_of(&d.b, r));
                if a != b {
                    changed.push(r);
                    continue;
                }
                table = flush(table, &mut changed);
                table = table.child(if layout == Layout::Unified {
                    line(d.base + r * ROW, Kind::Context, &a, &b, view)
                } else {
                    div()
                        .flex()
                        .child(div().flex_1().min_w_0().overflow_hidden().child(line(
                            d.base + r * ROW,
                            Kind::Context,
                            &a,
                            &b,
                            view,
                        )))
                        .child(div().w(px(1.)).bg(theme::widget_border()))
                        .child(div().flex_1().min_w_0().overflow_hidden().child(line(
                            d.base + r * ROW,
                            Kind::Context,
                            &b,
                            &a,
                            view,
                        )))
                });
            }
            table = flush(table, &mut changed);
            if shown_end < h.end {
                let hidden = h.end - shown_end;
                let key = h.start;
                table = table.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(10.))
                        .h(px(26.))
                        .font_family(theme::UI_FONT)
                        .child(
                            div()
                                .id(SharedString::from(format!("dv-more-{key}")))
                                .text_color(theme::text_link())
                                .cursor_pointer()
                                .child(format!(
                                    "Show {} more rows",
                                    fmt(hidden.min(ROWS_PER_HUNK * 4))
                                ))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    *this.more.entry(key).or_insert(0) += ROWS_PER_HUNK * 4;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .text_color(theme::description_foreground())
                                .child(format!("({} not shown)", fmt(hidden))),
                        ),
                );
            }
            file = file.child(table);
        }

        out.child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(10.))
                    .px(px(12.))
                    .pb(px(12.))
                    .child(nav)
                    .child(file),
            )
            .into_any_element()
    }
}

fn fmt(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_changed_rows_into_hunks_with_context() {
        let a = vec![0u8; 16 * 100];
        let mut b = a.clone();
        b[16 * 10 + 3] = 1;
        b[16 * 11] = 2;
        b[16 * 11 + 1] = 2;
        b[16 * 50] = 3;
        let runs = changed_runs(&a, &b, 0, 100);
        assert_eq!(runs, vec![(10, 12, 3), (50, 51, 1)]);
        let hs = hunks(&runs, 3, &[], 0, 100);
        assert_eq!(hs.len(), 2);
        assert_eq!((hs[0].start, hs[0].end, hs[0].gap_before), (7, 15, 7));
        assert_eq!(
            (hs[1].start, hs[1].prev_end, hs[1].gap_before),
            (47, 15, 32)
        );
        // Revealing the rows between them joins the two hunks.
        assert_eq!(hunks(&runs, 3, &[(15, 47)], 0, 100).len(), 1);
        assert_eq!(diffstat(0, 100), [0; 5]);
        assert_eq!(diffstat(3, 100), [1, 2, 0, 0, 0]);
        assert_eq!(fmt(1234567), "1,234,567");
    }
}
