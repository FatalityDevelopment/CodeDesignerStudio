//! The Memory editor (`web/src/contrib/console/memoryEditor.tsx`): any memory space the target describes, as hex
//! and text, 16 bytes a row. Spaces can be 4 GiB, so rows are paged (wheel, keys, Go to) instead of one giant
//! scroll area. Bytes that cannot be read show as ??; writable spaces take typed hex. Refreshes on every pause,
//! and every half second while running when Live is on; bytes that changed since the last read are highlighted.

use std::{cell::Cell, collections::HashSet, rc::Rc, time::Duration};

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{
    App, AppContext, Bounds, ClickEvent, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Render,
    ScrollEvent, SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window,
    canvas,
    component::{
        Sizable,
        button::Button,
        input::{Input, InputEvent, InputState},
        menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
    },
    div,
    prelude::FluentBuilder,
    px, rgb,
};

use super::{
    cdp::{self, Cdp, pb},
    disassembly::parse_address,
    target::{self, State},
};
use crate::{base::icons, theme, workbench::parts};

pub const MEMORY: &str = "console.memory";

/// Where the Memory editor should show next (Show in Memory from another view): space, address, a serial.
#[derive(Default)]
struct Request(Option<(String, u64, u64)>);
impl gpui_kit::Global for Request {}

/// Opens the Memory editor at `address` in `space` (the address as the CPU sees it).
pub fn show(space: String, address: u64, window: &mut Window, cx: &mut App) {
    let r = cx.default_global::<Request>();
    let serial = r.0.as_ref().map(|x| x.2 + 1).unwrap_or(1);
    r.0 = Some((space, address, serial));
    crate::platform::commands::execute("console.openMemory", window, cx);
}
const ROW: f32 = 20.;
const COLUMNS: u64 = 16;
const LIVE: Duration = Duration::from_millis(500);

/// A write waiting for the ones typed before it, and the emulator it is for (None: a memory dump's file).
type Write = (pb::WriteMemoryRequest, Option<Cdp>);

/// A byte with one of its digits typed over.
fn with_digit(old: u8, digit: u8, high: bool) -> u8 {
    if high {
        (digit << 4) | (old & 0x0f)
    } else {
        (old & 0xf0) | digit
    }
}

struct Page {
    address: u64,
    data: Vec<u8>,
    unreadable: Vec<(u64, u64)>,
}

impl Page {
    fn holds(&self, address: u64) -> bool {
        address
            .checked_sub(self.address)
            .is_some_and(|o| o < self.data.len() as u64)
    }

    /// The byte at `address`; None when it is not on the page or cannot be read.
    fn byte(&self, address: u64) -> Option<u8> {
        let offset = address.checked_sub(self.address)?;
        let byte = self.data.get(usize::try_from(offset).ok()?).copied()?;
        self.readable(offset).then_some(byte)
    }

    fn readable(&self, offset: u64) -> bool {
        !self
            .unreadable
            .iter()
            .any(|(from, len)| offset >= *from && offset < from + len)
    }
}

pub struct MemoryEditor {
    focus: FocusHandle,
    goto: Entity<InputState>,
    space: Option<String>,
    top_row: u64,
    rows: u64,
    page: Option<Page>,
    changed: HashSet<u64>,
    cursor: Option<u64>,
    /// Typing the high nibble of the cursor's byte (the next digit types the low one).
    high: bool,
    /// The byte at the cursor with its high digit typed: the page may not show it yet when the low one is.
    typed: u8,
    live: bool,
    problem: Option<String>,
    reads: u64,
    seen_pauses: u64,
    seen_request: u64,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    writes: mpsc::UnboundedSender<Write>,
    _writer: Task<()>,
    _live: Option<Task<()>>,
    _subscription: Subscription,
}

/// The ASCII a byte shows as ('.' for what does not print).
fn ascii(b: u8) -> char {
    if (0x20..0x7f).contains(&b) {
        b as char
    } else {
        '.'
    }
}

/// The innermost region holding `address`.
fn region_at(regions: &[pb::Region], address: u64) -> Option<&pb::Region> {
    let region = regions
        .iter()
        .find(|r| address >= r.start && address < r.start + r.length)?;
    region_at(&region.children, address).or(Some(region))
}

/// A register's width in bytes (at least one).
fn register_bytes(register: &pb::IoRegister) -> u64 {
    u64::from(register.bits.div_ceil(8)).max(1)
}

/// The device register holding `address`, and the region that lists it.
pub(super) fn register_at(
    regions: &[pb::Region],
    address: u64,
) -> Option<(&pb::IoRegister, &pb::Region)> {
    for region in regions {
        if address < region.start || address >= region.start + region.length {
            continue;
        }
        if let Some(hit) = register_at(&region.children, address) {
            return Some(hit);
        }
        if let Some(r) = region
            .io_registers
            .iter()
            .find(|r| address >= r.address && address < r.address + register_bytes(r))
        {
            return Some((r, region));
        }
    }
    None
}

/// A register field's value as the panel shows it: decimal for one bit, else hex, with its name.
fn field_text(field: &pb::Bitfield, value: u64) -> String {
    let n = if field.width == 1 {
        value.to_string()
    } else {
        format!("0x{value:x}")
    };
    match field.values.get(&value) {
        Some(name) => format!("{n} ({name})"),
        None => n,
    }
}

/// A register value split into its fields, lowest first.
fn decode_fields(register: &pb::IoRegister, value: u64) -> Vec<(&pb::Bitfield, u64)> {
    let mut fields: Vec<&pb::Bitfield> = register.fields.iter().collect();
    fields.sort_by_key(|f| f.lsb);
    fields
        .into_iter()
        .map(|f| {
            let mask = if f.width >= 64 {
                u64::MAX
            } else {
                (1u64 << f.width) - 1
            };
            let v = value.checked_shr(f.lsb).unwrap_or(0) & mask;
            (f, v)
        })
        .collect()
}

/// The value at an offset of the page as u8, u16 and u32 (little-endian).
fn values_at(page: &Page, address: u64) -> Option<String> {
    let o = address.checked_sub(page.address)? as usize;
    let d = &page.data;
    let u8 = *d.get(o)?;
    let mut parts = vec![format!("u8 {u8}")];
    if o + 1 < d.len() {
        parts.push(format!("u16 {}", u16::from_le_bytes([d[o], d[o + 1]])));
    }
    if o + 3 < d.len() {
        let v = u32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]]);
        parts.push(format!("u32 0x{v:x} ({v})"));
    }
    Some(parts.join(" · "))
}

impl MemoryEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let goto = cx.new(|cx| InputState::new(window, cx).placeholder("Go to address…"));
        let subscription = cx.subscribe_in(
            &goto,
            window,
            |this, state, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let text = state.read(cx).value().to_string();
                    match (parse_address(&text), this.space(cx)) {
                        (Some(address), Some(space)) => {
                            // Addresses are typed as the CPU sees them; the space starts at its base.
                            let offset = address
                                .saturating_sub(space.base)
                                .min(space.size.saturating_sub(1));
                            this.top_row = (offset / COLUMNS).saturating_sub(this.rows / 3);
                            this.cursor = Some(offset);
                            this.high = true;
                            this.read(cx);
                            this.focus.focus(window, cx);
                        }
                        _ => {
                            this.problem = Some(format!("'{text}' is not a hex address."));
                            cx.notify();
                        }
                    }
                }
            },
        );
        // One after another: two digits of a byte written at once could reach the emulator the other way round.
        let (writes, mut waiting) = mpsc::unbounded::<Write>();
        let writer = cx.spawn(async move |this, cx| {
            while let Some((request, cdp)) = waiting.next().await {
                let failed = match cdp {
                    Some(cdp) => cdp::run(async move { cdp.memory_client().write(request).await })
                        .await
                        .and_then(|r| r.map(|_| ()).map_err(|e| cdp::describe(&e)))
                        .err(),
                    None => {
                        cx.update(|cx| super::memory_dump::write_memory(cx, request, |_| {}));
                        None
                    }
                };
                let alive = this.update(cx, |this, cx| {
                    if let Some(e) = failed {
                        target::log(cx, format!("[error] Memory.Write: {e}"));
                    }
                    this.read(cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        Self {
            focus: cx.focus_handle(),
            goto,
            space: None,
            top_row: 0,
            rows: 24,
            page: None,
            changed: HashSet::new(),
            cursor: None,
            high: true,
            typed: 0,
            live: false,
            problem: None,
            reads: 0,
            seen_pauses: u64::MAX,
            seen_request: 0,
            bounds: Rc::new(Cell::new(None)),
            writes,
            _writer: writer,
            _live: None,
            _subscription: subscription,
        }
    }

    /// The space shown: the one picked, else the first plain memory (EE RAM), else the first.
    fn space(&self, cx: &App) -> Option<pb::MemorySpace> {
        let d = target::description(cx)?;
        self.space
            .as_ref()
            .and_then(|id| d.spaces.iter().find(|s| &s.id == id))
            .or_else(|| {
                d.spaces
                    .iter()
                    .find(|s| s.kind == pb::SpaceKind::Memory as i32)
            })
            .or(d.spaces.first())
            .cloned()
    }

    fn read(&mut self, cx: &mut Context<Self>) {
        let Some(space) = self.space(cx) else { return };
        let address = self.top_row * COLUMNS;
        let length = (self.rows * COLUMNS).min(space.size.saturating_sub(address));
        if length == 0 {
            self.page = None;
            cx.notify();
            return;
        }
        self.reads += 1;
        let mine = self.reads;
        let weak = cx.entity().downgrade();
        let request = pb::ReadMemoryRequest {
            range: Some(pb::AddressRange {
                space: space.id.clone(),
                address,
                length,
            }),
            peek: true,
        };
        super::memory_dump::read_memory(cx, request, move |reply, cx| {
            let _ = weak.update(cx, |this, cx| {
                if mine != this.reads {
                    return;
                }
                let next = Page {
                    address,
                    data: reply.data,
                    unreadable: reply
                        .unreadable
                        .iter()
                        .map(|u| (u.offset, u.length))
                        .collect(),
                };
                this.changed = match &this.page {
                    Some(before) if before.address == next.address => next
                        .data
                        .iter()
                        .enumerate()
                        .filter(|(i, b)| before.data.get(*i).is_some_and(|old| old != *b))
                        .map(|(i, _)| address + i as u64)
                        .collect(),
                    _ => HashSet::new(),
                };
                this.page = Some(next);
                this.problem = None;
                cx.notify();
            });
        });
    }

    fn write_byte(&mut self, offset: u64, value: u8, cx: &mut Context<Self>) {
        let Some(space) = self.space(cx) else { return };
        let cdp = match super::memory_dump::get(cx, &space.id) {
            Some(_) => None,
            None => match target::connection(cx) {
                Some(cdp) => Some(cdp),
                None => return,
            },
        };
        let request = pb::WriteMemoryRequest {
            address: Some(pb::Address {
                space: space.id,
                address: offset,
            }),
            data: vec![value],
        };
        let _ = self.writes.unbounded_send((request, cdp));
    }

    /// Typed hex overwrites the cursor's byte a digit at a time, as the web build's.
    fn type_digit(&mut self, cursor: u64, digit: u8, cx: &mut Context<Self>) {
        // Scrolled away from the cursor (or its row is still being read): shown first, so nothing is written unseen.
        if !self.page.as_ref().is_some_and(|p| p.holds(cursor)) {
            let high = self.high;
            self.move_cursor(cursor as i64, cx);
            self.high = high;
            return;
        }
        if self.high {
            let old = self.page.as_ref().and_then(|p| p.byte(cursor));
            self.typed = with_digit(old.unwrap_or(0), digit, true);
            self.high = false;
            // A byte that cannot be read is written once both its digits are known.
            if old.is_some() {
                self.write_byte(cursor, self.typed, cx);
            }
            cx.notify();
        } else {
            self.write_byte(cursor, with_digit(self.typed, digit, false), cx);
            self.move_cursor(cursor as i64 + 1, cx);
        }
    }

    fn scroll_rows(&mut self, delta: i64, cx: &mut Context<Self>) {
        let Some(space) = self.space(cx) else { return };
        let last = (space.size / COLUMNS).saturating_sub(self.rows);
        self.top_row = (self.top_row as i64 + delta).clamp(0, last as i64) as u64;
        self.read(cx);
    }

    fn move_cursor(&mut self, to: i64, cx: &mut Context<Self>) {
        let Some(space) = self.space(cx) else { return };
        let c = to.clamp(0, space.size as i64 - 1) as u64;
        self.cursor = Some(c);
        self.high = true;
        let row = c / COLUMNS;
        if row < self.top_row {
            self.top_row = row;
            self.read(cx);
        } else if row >= self.top_row + self.rows {
            self.top_row = row + 1 - self.rows;
            self.read(cx);
        }
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let Some(cursor) = self.cursor else {
            match key {
                "pagedown" => self.scroll_rows(self.rows as i64 - 1, cx),
                "pageup" => self.scroll_rows(-(self.rows as i64 - 1), cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        };
        let c = cursor as i64;
        match key {
            "left" => self.move_cursor(c - 1, cx),
            "right" => self.move_cursor(c + 1, cx),
            "up" => self.move_cursor(c - COLUMNS as i64, cx),
            "down" => self.move_cursor(c + COLUMNS as i64, cx),
            "pagedown" => self.move_cursor(c + (self.rows as i64 - 1) * COLUMNS as i64, cx),
            "pageup" => self.move_cursor(c - (self.rows as i64 - 1) * COLUMNS as i64, cx),
            "escape" => {
                self.cursor = None;
                cx.notify();
            }
            k if k.len() == 1
                && k.chars().all(|ch| ch.is_ascii_hexdigit())
                && !event.keystroke.modifiers.control =>
            {
                if !self.space(cx).is_some_and(|s| s.writable) {
                    self.problem = Some("This space is read-only.".into());
                    cx.notify();
                } else {
                    self.type_digit(cursor, u8::from_str_radix(k, 16).unwrap_or(0), cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = f32::from(event.delta.pixel_delta(px(ROW)).y);
        let rows = -(delta / ROW).round() as i64;
        if rows != 0 {
            self.scroll_rows(rows, cx);
        }
    }

    /// Live: a read every half second while the target runs.
    fn set_live(&mut self, live: bool, cx: &mut Context<Self>) {
        self.live = live;
        self._live = live.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LIVE).await;
                    let ok = this.update(cx, |this, cx| {
                        if target::is_connected(cx) && !target::is_paused(cx) {
                            this.read(cx);
                        }
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            })
        });
        cx.notify();
    }
}

impl Focusable for MemoryEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for MemoryEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A memory dump reads without an emulator.
        let connected = target::console(cx).is_some_and(|c| c.state == State::Connected)
            || super::memory_dump::any(cx);
        let Some(d) = target::description(cx).filter(|_| connected).cloned() else {
            return div()
                .p(px(20.))
                .text_color(theme::description_foreground())
                .child("No emulator is connected. Start one from Run and Debug.")
                .into_any_element();
        };
        let Some(space) = self.space(cx) else {
            return div()
                .p(px(20.))
                .child("This emulator describes no memory.")
                .into_any_element();
        };

        if let Some(b) = self.bounds.get() {
            let rows = ((f32::from(b.size.height) / ROW).floor() as u64).max(1);
            if rows != self.rows {
                self.rows = rows;
                self.read(cx);
            }
        }
        // A Show in Memory request: its space, with the address a third of the way down.
        if let Some((space_id, address, serial)) =
            cx.try_global::<Request>().and_then(|r| r.0.clone())
            && serial != self.seen_request
        {
            self.seen_request = serial;
            self.space = Some(space_id);
            if let Some(space) = self.space(cx) {
                let offset = address
                    .saturating_sub(space.base)
                    .min(space.size.saturating_sub(1));
                self.top_row = (offset / COLUMNS).saturating_sub(self.rows / 3);
                self.cursor = Some(offset);
                self.high = true;
                self.page = None;
                self.read(cx);
            }
        }
        let pauses = target::console(cx).map(|c| c.pauses).unwrap_or(0);
        if pauses != self.seen_pauses {
            self.seen_pauses = pauses;
            self.read(cx);
        }

        let digits = format!("{:x}", space.base + space.size.saturating_sub(1))
            .len()
            .max(8);
        let weak = cx.entity().downgrade();
        let options: Vec<(String, String)> = d
            .spaces
            .iter()
            .map(|s| (s.id.clone(), s.name.clone()))
            .collect();
        let live = self.live;
        let toolbar = div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .py(px(4.))
            .border_b_1()
            .border_color(theme::widget_border())
            .text_size(px(12.))
            .font_family(theme::UI_FONT)
            .child(
                Button::new("memory-space")
                    .label(space.name.clone())
                    .dropdown_caret(true)
                    .outline()
                    .xsmall()
                    .bg(theme::dropdown_bg())
                    .border_color(theme::dropdown_border())
                    .rounded(px(2.))
                    .dropdown_menu(move |mut menu, _, _| {
                        for (id, name) in &options {
                            let weak = weak.clone();
                            let id = id.clone();
                            menu = menu.item(PopupMenuItem::new(name.clone()).on_click(
                                move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.space = Some(id.clone());
                                        this.top_row = 0;
                                        this.cursor = None;
                                        this.page = None;
                                        this.read(cx);
                                    });
                                },
                            ));
                        }
                        menu
                    }),
            )
            .child(div().w(px(170.)).child(Input::new(&self.goto).xsmall()))
            .child(
                parts::action_button(
                    "memory-live",
                    if live { icons::EYE } else { icons::EYE_CLOSED },
                )
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(if live {
                        "Live: refreshing while running"
                    } else {
                        "Live: off"
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    let live = !this.live;
                    this.set_live(live, cx);
                })),
            )
            .child(
                parts::action_button("memory-refresh", icons::REFRESH)
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Refresh").build(window, cx)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.read(cx))),
            )
            .child(div().text_color(theme::description_foreground()).child({
                let at = self.cursor.unwrap_or(self.top_row * COLUMNS);
                let region = region_at(&space.regions, at)
                    .map(|r| {
                        if r.view.is_empty() {
                            r.name.clone()
                        } else {
                            format!("{} · {}", r.name, r.view)
                        }
                    })
                    .unwrap_or_default();
                match (region.is_empty(), space.writable) {
                    (_, true) => region,
                    (true, false) => "read-only".into(),
                    (false, false) => format!("{region} · read-only"),
                }
            }));

        let header = div()
            .h(px(ROW))
            .flex()
            .flex_shrink_0()
            .items_center()
            .px(px(12.))
            .gap(px(8.))
            .text_color(theme::description_foreground())
            .border_b_1()
            .border_color(theme::panel_border())
            .child(div().w(px(digits as f32 * 8. + 8.)).flex_none())
            .children((0..COLUMNS).map(|i| div().w(px(18.)).flex_none().child(format!("{i:02X}"))))
            .child(div().pl(px(8.)).child("Decoded Text"));

        let page = self.page.as_ref();
        let cursor = self.cursor;
        let high = self.high;
        // The CPU that sees this space, for Show in Disassembly and watchpoints.
        let cpu = d
            .cpus
            .iter()
            .find(|c| space.cpus.contains(&c.id))
            .or(d.cpus.first())
            .map(|c| (c.id.clone(), c.code_space == space.id));
        let base = space.base;
        let rows = (0..self.rows).filter_map(|r| {
            let row_address = (self.top_row + r) * COLUMNS;
            if row_address >= space.size {
                return None;
            }
            let mut text = String::new();
            let bytes = (0..COLUMNS).map(|i| {
                let address = row_address + i;
                let value = page.and_then(|p| {
                    let off = address.checked_sub(p.address)?;
                    p.data
                        .get(off as usize)
                        .copied()
                        .filter(|_| p.readable(off))
                });
                text.push(value.map(ascii).unwrap_or(' '));
                let at_cursor = cursor == Some(address);
                div()
                    .id(SharedString::from(format!("mem-{address:x}")))
                    .w(px(18.))
                    .flex_none()
                    .when(at_cursor, |d| {
                        d.bg(if high { rgb(0x264f78) } else { rgb(0x3a6ea5) })
                    })
                    .text_color(if value.is_none() {
                        rgb(0x6e7681)
                    } else if self.changed.contains(&address) {
                        rgb(0xf48771)
                    } else {
                        rgb(0xd4d4d4)
                    })
                    .child(
                        value
                            .map(|b| format!("{b:02X}"))
                            .unwrap_or_else(|| "??".into()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.cursor = Some(address);
                        this.high = true;
                        this.focus.focus(window, cx);
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, _, _, cx| {
                            this.cursor = Some(address);
                            this.high = true;
                            cx.notify();
                        }),
                    )
                    .context_menu({
                        let cpu = cpu.clone();
                        let space_id = space.id.clone();
                        move |menu, _, _| {
                            let text = format!("{:0digits$X}", base + address);
                            let code = cpu
                                .as_ref()
                                .filter(|(_, code)| *code)
                                .map(|(c, _)| c.clone());
                            let (w, r) = (cpu.clone(), cpu.clone());
                            let (space_w, space_r) = (space_id.clone(), space_id.clone());
                            let copied = text.clone();
                            menu.item(PopupMenuItem::new("Copy Address").on_click(
                                move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))
                                },
                            ))
                            .item(PopupMenuItem::new("Ask Claude About This Address").on_click({
                                let (text, space) = (text.clone(), space_id.clone());
                                move |_, window, cx| {
                                    super::ai_studio::ask_claude(
                                        format!(
                                            "What is at {text} in {space}? Check its label with label_at and its value across snapshots with code_value_history, then find what reads and writes it with the emulator's watchpoints or trace. Tell me what it is, and label it with label_add once you are sure."
                                        ),
                                        window,
                                        cx,
                                    )
                                }
                            }))
                            .item(
                                PopupMenuItem::new("Show in Disassembly")
                                    .disabled(code.is_none())
                                    .on_click(move |_, window, cx| {
                                        if let Some(cpu) = &code {
                                            super::disassembly::show(cpu, address, window, cx);
                                        }
                                    }),
                            )
                            .separator()
                            .item(
                                PopupMenuItem::new("Break on Write (4 bytes)")
                                    .disabled(w.is_none())
                                    .on_click(move |_, _, cx| {
                                        if let Some((cpu, _)) = &w {
                                            target::add_watchpoint(
                                                cpu.clone(),
                                                space_w.clone(),
                                                address,
                                                4,
                                                pb::BreakpointKind::Write,
                                                cx,
                                            );
                                        }
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Break on Read (4 bytes)")
                                    .disabled(r.is_none())
                                    .on_click(move |_, _, cx| {
                                        if let Some((cpu, _)) = &r {
                                            target::add_watchpoint(
                                                cpu.clone(),
                                                space_r.clone(),
                                                address,
                                                4,
                                                pb::BreakpointKind::Read,
                                                cx,
                                            );
                                        }
                                    }),
                            )
                        }
                    })
            });
            let row = div()
                .h(px(ROW))
                .flex()
                .items_center()
                .px(px(12.))
                .gap(px(8.))
                .hover(|s| s.bg(theme::list_hover()))
                .child(
                    div()
                        .w(px(digits as f32 * 8. + 8.))
                        .flex_none()
                        .text_color(rgb(0x6e7681))
                        .child(format!("{:0digits$X}", space.base + row_address)),
                )
                .children(bytes.collect::<Vec<_>>());
            Some(
                row.child(
                    div()
                        .pl(px(8.))
                        .text_color(rgb(0xce9178))
                        .whitespace_nowrap()
                        .child(text),
                ),
            )
        });

        let bounds = self.bounds.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(theme::MONO_FONT)
            .text_size(px(13.))
            .child(toolbar)
            .when_some(self.problem.clone(), |d, p| {
                d.child(
                    div()
                        .px(px(12.))
                        .py(px(4.))
                        .text_color(rgb(0xf48771))
                        .font_family(theme::UI_FONT)
                        .text_size(px(12.))
                        .child(p),
                )
            })
            .child(header)
            .child(
                div()
                    .id("memory-rows")
                    .key_context("Memory")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .on_scroll(cx.listener(Self::on_scroll))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
                    )
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .children(rows.collect::<Vec<_>>()),
            )
            .when_some(
                self.cursor
                    .and_then(|c| register_panel(&space, c, self.page.as_ref())),
                |d, panel| d.child(panel),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(12.))
                    .py(px(3.))
                    .border_t_1()
                    .border_color(theme::panel_border())
                    .font_family(theme::UI_FONT)
                    .text_size(px(12.))
                    .text_color(theme::description_foreground())
                    .child(match self.cursor {
                        Some(c) => {
                            let values = self
                                .page
                                .as_ref()
                                .filter(|p| c >= p.address && p.readable(c - p.address))
                                .and_then(|p| values_at(p, c));
                            match values {
                                Some(v) => format!("{:0digits$X} = {v}", space.base + c),
                                None => format!("{:0digits$X}", space.base + c),
                            }
                        }
                        None => format!(
                            "{}: {} bytes",
                            space.name,
                            super::map_views::thousands(space.size)
                        ),
                    }),
            )
            .into_any_element()
    }
}

/// The device register under the cursor: its name and what it is, and its fields decoded from the bytes read.
fn register_panel(
    space: &pb::MemorySpace,
    cursor: u64,
    page: Option<&Page>,
) -> Option<gpui_kit::AnyElement> {
    let (register, region) = register_at(&space.regions, cursor)?;
    let length = register_bytes(register);
    let value = page.and_then(|p| {
        let from = register.address.checked_sub(p.address)?;
        if from + length > p.data.len() as u64
            || length > 8
            || !(from..from + length).all(|o| p.readable(o))
        {
            return None;
        }
        let mut bytes = [0u8; 8];
        bytes[..length as usize].copy_from_slice(&p.data[from as usize..(from + length) as usize]);
        Some(u64::from_le_bytes(bytes))
    });
    let access = match pb::IoAccess::try_from(register.access) {
        Ok(pb::IoAccess::ReadOnly) => "read-only",
        Ok(pb::IoAccess::WriteOnly) => "write-only",
        _ => "",
    };
    let about = [
        register.description.clone(),
        region.name.clone(),
        format!("{}-bit", register.bits),
        access.to_owned(),
    ]
    .into_iter()
    .filter(|t| !t.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    let head =
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(rgb(0x9cdcfe))
                    .child(register.name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme::description_foreground())
                    .child(about),
            )
            .child(match value {
                Some(v) => div()
                    .font_family(theme::MONO_FONT)
                    .child(format!("0x{v:0width$x}", width = (length * 2) as usize)),
                None => div().text_color(theme::description_foreground()).child(
                    if access == "write-only" {
                        "cannot be read back"
                    } else {
                        "not read"
                    },
                ),
            });
    let fields =
        value.filter(|_| !register.fields.is_empty()).map(|v| {
            div().flex().flex_wrap().gap(px(4.)).children(
                decode_fields(register, v).into_iter().map(|(f, value)| {
                    let bits = if f.width > 1 {
                        format!("{}-{}", f.lsb, f.lsb + f.width - 1)
                    } else {
                        f.lsb.to_string()
                    };
                    let tip: SharedString = format!("{}\nbits {bits}", f.description).into();
                    div()
                        .id(SharedString::from(format!("field-{}", f.name)))
                        .px(px(5.))
                        .rounded(px(3.))
                        .bg(if value != 0 {
                            gpui_kit::rgba(0x0e639c66)
                        } else {
                            gpui_kit::rgba(0xffffff0d)
                        })
                        .child(format!("{} {}", f.name, field_text(f, value)))
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                        })
                }),
            )
        });
    Some(
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(4.))
            .px(px(12.))
            .py(px(6.))
            .border_t_1()
            .border_color(theme::panel_border())
            .font_family(theme::UI_FONT)
            .text_size(px(12.))
            .child(head)
            .when_some(fields, |d, f| d.child(f))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_unreadable_bytes_and_ascii() {
        let page = Page {
            address: 0x100,
            data: vec![0x41, 0, 0x7f],
            unreadable: vec![(1, 1)],
        };
        assert!(page.readable(0));
        assert!(!page.readable(1));
        assert_eq!(ascii(0x41), 'A');
        assert_eq!(ascii(0x7f), '.');
    }

    #[test]
    fn finds_registers_and_decodes_fields() {
        let field = |name: &str, lsb: u32, width: u32| pb::Bitfield {
            name: name.into(),
            lsb,
            width,
            values: [(1u64, "on".to_string())].into(),
            ..Default::default()
        };
        let register = pb::IoRegister {
            name: "CTRL".into(),
            address: 0x1000_0010,
            bits: 32,
            fields: vec![field("HIGH", 4, 4), field("EN", 0, 1)],
            ..Default::default()
        };
        let regions = vec![pb::Region {
            name: "Timers".into(),
            start: 0x1000_0000,
            length: 0x100,
            children: vec![pb::Region {
                name: "Timer 0".into(),
                start: 0x1000_0000,
                length: 0x40,
                io_registers: vec![register],
                ..Default::default()
            }],
            ..Default::default()
        }];
        assert_eq!(
            region_at(&regions, 0x1000_0013).map(|r| r.name.as_str()),
            Some("Timer 0")
        );
        assert_eq!(
            region_at(&regions, 0x1000_0080).map(|r| r.name.as_str()),
            Some("Timers")
        );
        let (hit, region) = register_at(&regions, 0x1000_0013).expect("inside CTRL");
        assert_eq!(
            (hit.name.as_str(), region.name.as_str()),
            ("CTRL", "Timer 0")
        );
        assert!(register_at(&regions, 0x1000_0014).is_none());
        let decoded: Vec<String> = decode_fields(hit, 0x31)
            .into_iter()
            .map(|(f, v)| format!("{} {}", f.name, field_text(f, v)))
            .collect();
        assert_eq!(decoded, ["EN 1 (on)", "HIGH 0x3"]);
        let page = Page {
            address: 0,
            data: vec![1, 2, 3, 4],
            unreadable: vec![],
        };
        assert_eq!(
            values_at(&page, 0).as_deref(),
            Some("u8 1 · u16 513 · u32 0x4030201 (67305985)")
        );
    }

    #[test]
    fn a_byte_off_the_page_is_not_taken_for_one_on_it() {
        let page = Page {
            address: 0x100,
            data: vec![0x41, 0x42, 0x43],
            unreadable: vec![(1, 1)],
        };
        // The cursor above the page (scrolled down past it), on it, unreadable, and below it.
        assert_eq!(page.byte(0xf0), None);
        assert_eq!(page.byte(0x100), Some(0x41));
        assert_eq!(page.byte(0x101), None);
        assert_eq!(page.byte(0x103), None);
        assert!(!page.holds(0xf0) && page.holds(0x101) && !page.holds(0x103));
    }

    #[test]
    fn two_digits_make_the_byte_typed() {
        let high = with_digit(0xab, 1, true);
        assert_eq!((high, with_digit(high, 2, false)), (0x1b, 0x12));
    }
}
