//! Struct Finder: works out a game object's layout. Give the object's address and a size; the finder traces every
//! access to it while the game plays, then lists the fields the code touched (structs.rs): offset, size, a type
//! guess, reads and writes, the values seen and the instructions that did it (click one to open it in Disassembly).
//! Copy the layout as a C struct.

use std::time::Duration;

use futures::StreamExt;
use gpui_kit::{
    App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};

use super::{
    cdp::{self, Cdp, pb},
    hook_wizard::{heading, note, tool},
    hooks,
    structs::{self, Access, Field},
    target,
};
use crate::{
    base::{icons, storage},
    platform::{contributions::EditorInput, output},
    theme, workbench,
};

pub const STRUCT_FINDER: &str = "console.structFinder";
const STORED_BASE: &str = "structFinder.base";
const STORED_SIZE: &str = "structFinder.size";
const STORED_SECONDS: &str = "structFinder.seconds";
/// The most records read back from a trace.
const MAX_RECORDS: u64 = 200_000;
const ERROR: u32 = 0xf48771;

pub fn show(window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(
        EditorInput {
            type_id: STRUCT_FINDER,
            resource: "console-struct-finder".into(),
            title: "Struct Finder".into(),
            icon: icons::LIST_TREE,
            description: None,
        },
        true,
        window,
        cx,
    );
}

enum Found {
    Watching(u64),
    Reading,
    Fields {
        base: u32,
        size: u32,
        records: u64,
        fields: Vec<Field>,
    },
    Failed(String),
}

pub struct StructFinder {
    focus: FocusHandle,
    base: Entity<InputState>,
    size: Entity<InputState>,
    seconds: Entity<InputState>,
    found: Option<Found>,
    runs: u64,
}

fn input(
    key: &'static str,
    placeholder: &'static str,
    fallback: &str,
    window: &mut Window,
    cx: &mut Context<StructFinder>,
) -> Entity<InputState> {
    let state = cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(placeholder);
        s.set_value(
            storage::get_string(key).unwrap_or_else(|| fallback.to_owned()),
            window,
            cx,
        );
        s
    });
    cx.subscribe(&state, move |_, s, e: &InputEvent, cx| {
        if matches!(e, InputEvent::Change) {
            storage::set_soon(cx, key, s.read(cx).value().to_string());
        }
    })
    .detach();
    state
}

impl StructFinder {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            base: input(STORED_BASE, "00400000", "", window, cx),
            size: input(STORED_SIZE, "100", "100", window, cx),
            seconds: input(STORED_SECONDS, "10", "10", window, cx),
            found: None,
            runs: 0,
        }
    }

    fn busy(&self) -> bool {
        matches!(self.found, Some(Found::Watching(_) | Found::Reading))
    }

    fn fail(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.found = Some(Found::Failed(text.into()));
        cx.notify();
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        if self.busy() {
            return;
        }
        let Some(base) = hooks::parse_address(&self.base.read(cx).value()) else {
            return self.fail("Type the object's address, such as 00400000.", cx);
        };
        let Some(size) =
            hooks::parse_address(&self.size.read(cx).value()).filter(|s| (1..=0x10000).contains(s))
        else {
            return self.fail("Type the size to watch in hex, up to 10000 (64 KB).", cx);
        };
        let seconds: u64 = self
            .seconds
            .read(cx)
            .value()
            .trim()
            .parse()
            .unwrap_or(10)
            .clamp(1, 120);
        let Some(conn) = target::connection(cx) else {
            return self.fail("Start the game: the object is watched while it plays.", cx);
        };
        if !target::has_capability(cx, "trace.access") {
            return self.fail("This emulator cannot trace memory accesses.", cx);
        }
        if target::is_paused(cx) {
            return self.fail(
                "Resume the game: nothing touches the object while it is paused.",
                cx,
            );
        }
        self.runs += 1;
        let mine = self.runs;
        self.found = Some(Found::Watching(seconds));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let weak = this.clone();
            let result = trace_fields(cx, conn, base, size, seconds, move |cx| {
                let _ = weak.update(cx, |this, cx| {
                    if this.runs == mine {
                        this.found = Some(Found::Reading);
                        cx.notify();
                    }
                });
            })
            .await;
            let found = match result {
                Ok((records, fields)) => Found::Fields {
                    base,
                    size,
                    records,
                    fields,
                },
                Err(e) => Found::Failed(e),
            };
            finish(this, cx, mine, found);
        })
        .detach();

        fn finish(
            this: gpui_kit::WeakEntity<StructFinder>,
            cx: &mut gpui_kit::AsyncApp,
            mine: u64,
            found: Found,
        ) {
            let _ = this.update(cx, |this, cx| {
                if this.runs == mine {
                    this.found = Some(found);
                    cx.notify();
                }
            });
        }
    }
}

/// Watches EE RAM from `base` for `size` bytes for `seconds` while the game runs, and works out the fields its code
/// reads and writes there: how many accesses were recorded, and the fields. `reading` hears when the watch ends and
/// the records are read.
pub async fn trace_fields(
    cx: &mut gpui_kit::AsyncApp,
    conn: Cdp,
    base: u32,
    size: u32,
    seconds: u64,
    reading: impl FnOnce(&mut gpui_kit::AsyncApp),
) -> Result<(u64, Vec<structs::Field>), String> {
    let range = pb::AddressRange {
        space: "ee-ram".into(),
        address: u64::from(base & hooks::EE_MASK),
        length: u64::from(size),
    };
    {
        let c = conn.clone();
        let started = cdp::run(async move {
            c.trace_client()
                .start(pb::StartTraceRequest {
                    kind: pb::TraceKind::Access as i32,
                    cpus: vec!["ee".into()],
                    ranges: vec![range],
                    limit: MAX_RECORDS,
                })
                .await
        })
        .await;
        let id = match started {
            Ok(Ok(r)) => r.into_inner().id,
            Ok(Err(s)) => return Err(cdp::describe(&s)),
            Err(e) => return Err(e),
        };
        cx.background_executor()
            .timer(Duration::from_secs(seconds))
            .await;
        reading(cx);
        let mask = hooks::EE_MASK;
        let result = cdp::run(async move {
            let mut trace = conn.trace_client();
            let total = trace
                .stop(pb::StopTraceRequest { id: id.clone() })
                .await?
                .into_inner()
                .records;
            let mut records = Vec::new();
            if total > 0 {
                let mut stream = trace
                    .records(pb::TraceRecordsRequest {
                        id,
                        offset: 0,
                        limit: total.min(MAX_RECORDS),
                    })
                    .await?
                    .into_inner();
                while let Some(r) = stream.next().await {
                    records.push(r?);
                }
            }
            // The instructions that made the accesses, to tell FPU loads and stores.
            let mut pcs: Vec<u32> = records.iter().map(|r| r.pc as u32).collect();
            pcs.sort_unstable();
            pcs.dedup();
            let mut floats = std::collections::HashSet::new();
            let mut memory = conn.memory_client();
            for pc in pcs.iter().take(512) {
                let data = memory
                    .read(pb::ReadMemoryRequest {
                        range: Some(pb::AddressRange {
                            space: "ee".into(),
                            address: u64::from(*pc),
                            length: 4,
                        }),
                        peek: true,
                    })
                    .await?
                    .into_inner()
                    .data;
                if data.len() == 4
                    && structs::is_float_op(u32::from_le_bytes([
                        data[0], data[1], data[2], data[3],
                    ]))
                {
                    floats.insert(*pc);
                }
            }
            let accesses: Vec<Access> = records
                .iter()
                .filter_map(|r| {
                    let a = r.access.as_ref()?;
                    let address = a.address.as_ref()?.address as u32 & mask;
                    let value = a.value.as_ref().map(|v| {
                        if v.bytes.is_empty() {
                            v.u64.unwrap_or(0)
                        } else {
                            let mut b = [0u8; 8];
                            let n = v.bytes.len().min(8);
                            b[..n].copy_from_slice(&v.bytes[..n]);
                            u64::from_le_bytes(b)
                        }
                    });
                    Some(Access {
                        offset: address.wrapping_sub(base & mask),
                        length: a.length.max(1),
                        write: a.write,
                        pc: r.pc as u32,
                        value: value.unwrap_or(0),
                        float: floats.contains(&(r.pc as u32)),
                    })
                })
                .filter(|a| a.offset < size)
                .collect();
            Ok::<_, tonic::Status>(tonic::Response::new((total, accesses)))
        })
        .await;
        match result {
            Ok(Ok(r)) => {
                let (records, accesses) = r.into_inner();
                let fields = cx
                    .background_executor()
                    .spawn(async move { structs::fields(&accesses) })
                    .await;
                Ok((records, fields))
            }
            Ok(Err(s)) => Err(cdp::describe(&s)),
            Err(e) => Err(e),
        }
    }
}

impl Focusable for StructFinder {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn cell(text: impl Into<SharedString>, width: f32) -> gpui_kit::Div {
    div()
        .w(px(width))
        .flex_none()
        .overflow_hidden()
        .whitespace_nowrap()
        .child(text.into())
}

impl StructFinder {
    fn render_found(&self) -> Option<gpui_kit::AnyElement> {
        let (base, size, records, fields) = match self.found.as_ref()? {
            Found::Watching(s) => {
                return Some(note(format!("Watching for {s} seconds: play the part of the game that uses the object…"), None).into_any_element());
            }
            Found::Reading => {
                return Some(note("Reading what the trace recorded…", None).into_any_element());
            }
            Found::Failed(e) => return Some(note(e.clone(), Some(ERROR)).into_any_element()),
            Found::Fields {
                base,
                size,
                records,
                fields,
            } => (*base, *size, *records, fields),
        };
        if fields.is_empty() {
            return Some(
                note(
                    "Nothing touched this memory while it was watched: check the address, or play a part of the game that uses it.",
                    Some(ERROR),
                )
                .into_any_element(),
            );
        }
        let c_text = structs::c_struct("Object", base, size, fields);
        let header = div()
            .flex()
            .gap(px(8.))
            .px(px(6.))
            .py(px(3.))
            .text_color(theme::description_foreground())
            .child(cell("Offset", 70.))
            .child(cell("Size", 44.))
            .child(cell("Type", 64.))
            .child(cell("Reads", 64.))
            .child(cell("Writes", 64.))
            .child(cell("Values seen", 220.))
            .child(div().flex_1().child("Instructions"));
        let mut table = div()
            .flex()
            .flex_col()
            .rounded(px(2.))
            .border_1()
            .border_color(rgba(0xffffff1a))
            .font_family("Consolas")
            .text_size(px(12.))
            .child(header);
        for (i, f) in fields.iter().enumerate() {
            let values = {
                let mut shown: Vec<String> = f
                    .values
                    .iter()
                    .map(|v| structs::value_text(f.kind, *v))
                    .collect();
                if f.distinct > f.values.len() {
                    shown.push(format!("+{} more", f.distinct - f.values.len()));
                }
                shown.join(", ")
            };
            let mut pcs = div().flex_1().flex().flex_wrap().gap(px(6.));
            for (k, pc) in f.pcs.iter().copied().enumerate() {
                pcs = pcs.child(
                    div()
                        .id(("struct-pc", i * 16 + k))
                        .text_color(rgb(0x3794ff))
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(format!("{pc:08X}"))
                        .on_click(move |_, window, cx| {
                            super::disassembly::show("ee", u64::from(pc), window, cx)
                        }),
                );
            }
            table = table.child(
                div()
                    .flex()
                    .gap(px(8.))
                    .px(px(6.))
                    .py(px(2.))
                    .border_t_1()
                    .border_color(rgba(0xffffff10))
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(cell(format!("+{:X}", f.offset), 70.))
                    .child(cell(format!("{}", f.size), 44.))
                    .child(cell(f.kind.title(), 64.))
                    .child(cell(format!("{}", f.reads), 64.))
                    .child(cell(format!("{}", f.writes), 64.))
                    .child(cell(values, 220.))
                    .child(pcs),
            );
        }
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(heading("Fields"))
                        .child(note(
                            format!(
                                "{} fields from {records} accesses{}",
                                fields.len(),
                                if records >= MAX_RECORDS { " (the most kept)" } else { "" }
                            ),
                            None,
                        ))
                        .child(div().flex_1())
                        .child(tool("struct-copy", icons::COPY, "Copy as C Struct", true).on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(c_text.clone()));
                            output::log(cx, "Copied the struct.");
                        })),
                )
                .child(table)
                .child(note(
                    "Types are guesses: a float is what the FPU loads (lwc1), a pointer holds only EE RAM addresses, a flag only 0 and 1. Fields only show when the game touched them while it was watched.",
                    None,
                ))
                .into_any_element(),
        )
    }
}

impl Render for StructFinder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = target::is_connected(cx);
        let can = connected && !self.busy();
        let labelled = |label: &'static str, input: &Entity<InputState>, width: f32| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_color(theme::description_foreground())
                        .child(label),
                )
                .child(div().w(px(width)).child(Input::new(input).small()))
        };
        div()
            .id("struct-finder")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .p(px(18.))
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground())
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .child(div().text_size(px(20.)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Struct Finder"))
                    .child(div().text_color(theme::description_foreground()).child(
                        "Works out a game object's fields from how the game's code reads and writes it.",
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(10.))
                    .child(labelled("Object at", &self.base, 110.))
                    .child(labelled("Size (hex)", &self.size, 80.))
                    .child(labelled("Seconds", &self.seconds, 60.))
                    .child(
                        tool("struct-watch", icons::EYE, "Watch", can)
                            .tooltip(|w, cx| {
                                Tooltip::new("Trace every access to the object while the game plays").build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if can {
                                    this.watch(cx)
                                }
                            })),
                    ),
            )
            .when(!connected, |d| d.child(note("Start the game to watch an object.", None)))
            .child(note(
                "Find the object first: a value of it with the Cheat Scanner (your health, say), then the address it starts at, often in a register when the code reads it.",
                None,
            ))
            .children(self.render_found())
    }
}
