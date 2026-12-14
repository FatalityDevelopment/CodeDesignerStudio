//! The Memory editor (`web/src/contrib/console/memoryEditor.tsx`): any memory space the target describes, as hex
//! and text, 16 bytes a row. Spaces can be 4 GiB, so rows are paged (wheel, keys, Go to) instead of one giant
//! scroll area. Bytes that cannot be read show as ??; writable spaces take typed hex. Refreshes on every pause,
//! and every half second while running when Live is on; bytes that changed since the last read are highlighted.

use std::{cell::Cell, collections::HashSet, rc::Rc, time::Duration};

use gpui_kit::{
    App, AppContext, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Render,
    ScrollEvent, SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window,
    canvas,
    component::{
        Sizable,
        button::Button,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    div,
    prelude::FluentBuilder,
    px, rgb,
};

use super::{
    cdp::pb,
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

struct Page {
    address: u64,
    data: Vec<u8>,
    unreadable: Vec<(u64, u64)>,
}

impl Page {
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
    live: bool,
    problem: Option<String>,
    reads: u64,
    seen_pauses: u64,
    seen_request: u64,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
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
            live: false,
            problem: None,
            reads: 0,
            seen_pauses: u64::MAX,
            seen_request: 0,
            bounds: Rc::new(Cell::new(None)),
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
        target::call(
            cx,
            "Memory.Read",
            |c| async move { c.memory_client().read(request).await },
            move |reply, cx| {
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
            },
        );
    }

    fn write_byte(&mut self, offset: u64, value: u8, cx: &mut Context<Self>) {
        let Some(space) = self.space(cx) else { return };
        let weak = cx.entity().downgrade();
        let request = pb::WriteMemoryRequest {
            address: Some(pb::Address {
                space: space.id,
                address: offset,
            }),
            data: vec![value],
        };
        target::call(
            cx,
            "Memory.Write",
            |c| async move { c.memory_client().write(request).await },
            move |_, cx| {
                let _ = weak.update(cx, |this, cx| this.read(cx));
            },
        );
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
                // Typed hex overwrites the cursor's byte a nibble at a time, as the web build's.
                if !self.space(cx).is_some_and(|s| s.writable) {
                    self.problem = Some("This space is read-only.".into());
                    cx.notify();
                } else if let Some(page) = &self.page {
                    let digit = u8::from_str_radix(k, 16).unwrap_or(0);
                    let old = page
                        .data
                        .get((cursor - page.address) as usize)
                        .copied()
                        .unwrap_or(0);
                    let value = if self.high {
                        (digit << 4) | (old & 0x0f)
                    } else {
                        (old & 0xf0) | digit
                    };
                    self.write_byte(cursor, value, cx);
                    if self.high {
                        self.high = false;
                        cx.notify();
                    } else {
                        self.move_cursor(c + 1, cx);
                    }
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
        let connected = target::console(cx).is_some_and(|c| c.state == State::Connected);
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
        let toolbar =
            div()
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
                .child(div().text_color(theme::description_foreground()).child(
                    if space.writable {
                        String::new()
                    } else {
                        "read-only".into()
                    },
                ));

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
            .into_any_element()
    }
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
}
