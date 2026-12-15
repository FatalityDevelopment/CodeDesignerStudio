//! Access traces (`web/src/contrib/console/accessTrace.ts`, `accessTraceEditor.tsx`): which instructions load and
//! store in chosen ranges ("every instruction touching the CDVD S-command registers"), recorded by the emulator's
//! Trace service (trace.access). Choose ranges (here, or Trace Accesses on a Memory Map row), Record, play, Stop,
//! and read the accesses in order: the CPU, the PC and the function it is in (from the labels), load or store, the
//! register touched (from Describe) and the value.

use futures::StreamExt;
use gpui_kit::{
    App, AsyncApp, Context, FocusHandle, Focusable, Global, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, relative, rgb,
};

use super::{
    cdp::{self, pb},
    labels, target,
};
use crate::{
    base::icons::{self, Glyph, icon},
    theme,
    workbench::quick_input,
};

pub const ACCESS_TRACE: &str = "console.accessTrace";
/// Spaces whose accesses a PS2 emulator traces: the CPUs' buses and EE RAM. Other consoles trace their CPUs' buses
/// (the Xbox's "x86"), as Describe names them.
const PS2_TRACEABLE: [&str; 3] = ["ee", "ee-ram", "iop"];

/// The spaces the connected emulator traces.
pub fn traceable(cx: &App) -> Vec<String> {
    if super::cheats::console_id(cx) == "ps2" {
        return PS2_TRACEABLE.iter().map(|s| s.to_string()).collect();
    }
    let mut out: Vec<String> = Vec::new();
    for c in target::description(cx)
        .map(|d| d.cpus.clone())
        .unwrap_or_default()
    {
        if !c.code_space.is_empty() && !out.contains(&c.code_space) {
            out.push(c.code_space);
        }
    }
    out
}
/// Records read back, at most.
const READ_LIMIT: u64 = 100_000;
/// Rows drawn, at most (the rest are counted).
const SHOWN: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub struct TraceRange {
    pub space: String,
    pub address: u64,
    pub length: u64,
    pub name: String,
}

#[derive(Default)]
struct TraceState {
    ranges: Vec<TraceRange>,
    id: Option<String>,
    running: bool,
    records: Vec<pb::TraceRecord>,
    total: u64,
    error: Option<String>,
}

impl Global for TraceState {}

/// "iop 1f402016 3" or "ee 0x1000a000 0x100": a space (one of `traceable`), a hex address, and a length (hex with
/// 0x, else decimal).
pub fn parse_range(text: &str, traceable: &[String]) -> Result<TraceRange, String> {
    let parts: Vec<&str> = text.split_whitespace().collect();
    let (Some(space), Some(at)) = (parts.first(), parts.get(1)) else {
        return Err("Type a space, an address and a length: iop 1f402016 3".into());
    };
    if !traceable.iter().any(|t| t == space) {
        return Err(format!("Accesses are traced in {}.", traceable.join(", ")));
    }
    let address = u64::from_str_radix(at.trim_start_matches("0x"), 16)
        .map_err(|_| format!("\"{at}\" is not a hex address."))?;
    let length = match parts.get(2) {
        None => 4,
        Some(s) if s.starts_with("0x") => {
            u64::from_str_radix(&s[2..], 16).map_err(|_| format!("\"{s}\" is not a length."))?
        }
        Some(s) => s
            .parse::<u64>()
            .map_err(|_| format!("\"{s}\" is not a length."))?,
    };
    if length == 0 {
        return Err("The length must be at least 1.".into());
    }
    Ok(TraceRange {
        space: space.to_string(),
        address,
        length,
        name: format!("{space} {address:08X}+{length}"),
    })
}

pub fn can_trace(cx: &App, space: &str) -> bool {
    target::has_capability(cx, "trace.access") && traceable(cx).iter().any(|t| t == space)
}

/// Adds a range (Memory Map's Trace Accesses) and opens Access Trace.
pub fn trace(range: TraceRange, window: &mut Window, cx: &mut App) {
    let state = cx.default_global::<TraceState>();
    if !state.ranges.contains(&range) {
        state.ranges.push(range);
    }
    let input = crate::platform::contributions::EditorInput {
        type_id: ACCESS_TRACE,
        resource: ACCESS_TRACE.into(),
        title: "Access Trace".into(),
        icon: icons::PULSE,
        description: None,
    };
    crate::workbench::editors::open_editor(input, true, window, cx);
}

fn start(cx: &mut App) {
    let Some(cdp) = target::connection(cx) else {
        return;
    };
    let ranges: Vec<pb::AddressRange> = cx
        .default_global::<TraceState>()
        .ranges
        .iter()
        .map(|r| pb::AddressRange {
            space: r.space.clone(),
            address: r.address,
            length: r.length,
        })
        .collect();
    if ranges.is_empty() {
        return;
    }
    let task = cdp::run(async move {
        cdp.trace_client()
            .start(pb::StartTraceRequest {
                kind: pb::TraceKind::Access as i32,
                cpus: Vec::new(),
                ranges,
                limit: 0,
            })
            .await
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await;
        cx.update(|cx| {
            let s = cx.default_global::<TraceState>();
            match result {
                Ok(Ok(r)) => {
                    s.id = Some(r.into_inner().id);
                    s.running = true;
                    s.records.clear();
                    s.error = None;
                }
                Ok(Err(e)) => s.error = Some(cdp::describe(&e)),
                Err(e) => s.error = Some(e),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

fn stop(cx: &mut App) {
    let (Some(cdp), Some(id)) = (
        target::connection(cx),
        cx.default_global::<TraceState>().id.clone(),
    ) else {
        return;
    };
    let task = cdp::run(async move {
        let stopped = cdp
            .trace_client()
            .stop(pb::StopTraceRequest { id: id.clone() })
            .await?
            .into_inner();
        let mut stream = cdp
            .trace_client()
            .records(pb::TraceRecordsRequest {
                id,
                offset: 0,
                limit: READ_LIMIT,
            })
            .await?
            .into_inner();
        let mut records = Vec::new();
        while let Some(r) = stream.next().await {
            records.push(r?);
            if records.len() as u64 >= READ_LIMIT {
                break;
            }
        }
        Ok(tonic::Response::new((stopped.records, records)))
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await;
        cx.update(|cx| {
            let s = cx.default_global::<TraceState>();
            s.running = false;
            match result {
                Ok(Ok(r)) => {
                    let (total, records) = r.into_inner();
                    s.total = total;
                    s.records = records;
                }
                Ok(Err(e)) => s.error = Some(cdp::describe(&e)),
                Err(e) => s.error = Some(e),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// A record as a row: CPU, PC, function, store?, register, space, address, value.
struct Decoded {
    index: u64,
    cpu: String,
    pc: u64,
    function: String,
    write: bool,
    register: String,
    space: String,
    address: u64,
    value: String,
}

fn decode(cx: &App, r: &pb::TraceRecord) -> Option<Decoded> {
    let a = r.access.as_ref()?;
    let address = a.address.as_ref()?;
    let d = target::description(cx)?;
    let cpu = d.cpus.iter().find(|c| c.id == r.cpu);
    let function = cpu
        .and_then(|c| {
            let pc = labels::label_address(d, &c.code_space, r.pc);
            labels::labels(cx)?
                .near(&c.code_space, pc, 0x10000)
                .map(|(l, off)| labels::label_text(l, off))
        })
        .unwrap_or_else(|| {
            if r.module.is_empty() {
                String::new()
            } else {
                format!("{}+0x{:x}", r.module, r.module_offset)
            }
        });
    let register = d
        .spaces
        .iter()
        .find(|s| s.id == address.space)
        .and_then(|s| super::memory::register_at(&s.regions, address.address))
        .map(|(reg, _)| {
            let off = address.address - reg.address;
            if off > 0 {
                format!("{}+{off}", reg.name)
            } else {
                reg.name.clone()
            }
        })
        .unwrap_or_default();
    let value = a
        .value
        .as_ref()
        .map(|v| v.bytes.iter().rev().map(|b| format!("{b:02x}")).collect())
        .unwrap_or_default();
    Some(Decoded {
        index: r.index,
        cpu: r.cpu.clone(),
        pc: r.pc,
        function,
        write: a.write,
        register,
        space: address.space.clone(),
        address: address.address,
        value,
    })
}

pub struct AccessTrace {
    focus: FocusHandle,
}

impl AccessTrace {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
        }
    }
}

impl Focusable for AccessTrace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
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

impl Render for AccessTrace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = div()
            .id("access-trace")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .bg(theme::editor_bg());
        let muted = |t: String| div().text_color(theme::description_foreground()).child(t);
        if !target::is_connected(cx) {
            return page
                .child(div().p(px(16.)).child(muted(
                    "No emulator is connected. Start one from Run and Debug.".into(),
                )))
                .into_any_element();
        }
        if !target::has_capability(cx, "trace.access") {
            return page
                .child(div().p(px(16.)).child(muted(
                    "This emulator does not trace memory accesses.".into(),
                )))
                .into_any_element();
        }
        let state = cx.default_global::<TraceState>();
        let (running, ranges, error, total, has_run) = (
            state.running,
            state.ranges.clone(),
            state.error.clone(),
            state.total,
            state.id.is_some(),
        );
        let records: Vec<pb::TraceRecord> = state.records.iter().take(SHOWN).cloned().collect();
        let count = state.records.len();
        let mut chips = div().flex().flex_wrap().items_center().gap(px(4.));
        if ranges.is_empty() {
            chips = chips.child(muted(
                "Add ranges here, or right-click a register or block in the Memory Map.".into(),
            ));
        }
        for (i, r) in ranges.iter().enumerate() {
            let remove = r.clone();
            chips = chips.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .pl(px(8.))
                    .pr(px(2.))
                    .h(px(22.))
                    .rounded_full()
                    .border_1()
                    .border_color(theme::widget_border())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(12.))
                    .child(r.name.clone())
                    .when(!running, |d| {
                        d.child(
                            crate::workbench::parts::action_button(
                                SharedString::from(format!("trace-rm-{i}")),
                                icons::CLOSE,
                            )
                            .on_click(move |_, _, cx| {
                                cx.default_global::<TraceState>()
                                    .ranges
                                    .retain(|x| *x != remove);
                                cx.refresh_windows();
                            }),
                        )
                    }),
            );
        }
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .p(px(12.))
            .border_b_1()
            .border_color(theme::widget_border())
            .child(if running {
                tool(
                    "trace-stop",
                    icons::DEBUG_STOP,
                    Some("Stop".into()),
                    true,
                    true,
                )
                .on_click(|_, _, cx| stop(cx))
            } else {
                tool(
                    "trace-record",
                    icons::CIRCLE_FILLED,
                    Some("Record".into()),
                    !ranges.is_empty(),
                    true,
                )
                .on_click(|_, _, cx| start(cx))
            })
            .child(
                tool(
                    "trace-add",
                    icons::ADD,
                    Some("Add Range".into()),
                    !running,
                    false,
                )
                .on_click(|_, window, cx| {
                    quick_input::prompt(
                        "Trace accesses to: space, hex address, length (iop 1f402016 3)",
                        |text, _, cx| {
                            match parse_range(&text, &traceable(cx)) {
                                Ok(r) => {
                                    let s = cx.default_global::<TraceState>();
                                    if !s.ranges.contains(&r) {
                                        s.ranges.push(r);
                                    }
                                    s.error = None;
                                }
                                Err(e) => cx.default_global::<TraceState>().error = Some(e),
                            }
                            cx.refresh_windows();
                        },
                        window,
                        cx,
                    );
                }),
            )
            .child(chips)
            .child(div().flex_1())
            .child(muted(if running {
                "Recording… play, then Stop.".into()
            } else if has_run {
                format!(
                    "{total} access{}{}",
                    if total == 1 { "" } else { "es" },
                    if (total as usize) > records.len() {
                        format!(" (first {} shown)", records.len())
                    } else {
                        String::new()
                    }
                )
            } else {
                String::new()
            }));
        let mut table = div()
            .flex()
            .flex_col()
            .px(px(12.))
            .py(px(8.))
            .font_family(theme::MONO_FONT)
            .text_size(px(12.5))
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .h(px(22.))
                    .items_center()
                    .font_family(theme::UI_FONT)
                    .text_size(px(11.5))
                    .text_color(theme::description_foreground())
                    .child(div().w(px(60.)).child("#"))
                    .child(div().w(px(36.)).child("CPU"))
                    .child(div().w(px(80.)).child("PC"))
                    .child(div().w(px(220.)).child("Function"))
                    .child(div().w(px(44.)))
                    .child(div().w(px(170.)).child("Register"))
                    .child(div().w(px(80.)).child("Address"))
                    .child(div().child("Value")),
            );
        for (i, d) in records.iter().filter_map(|r| decode(cx, r)).enumerate() {
            let (cpu, pc, space, address) = (d.cpu.clone(), d.pc, d.space.clone(), d.address);
            table = table.child(
                div()
                    .flex()
                    .gap(px(10.))
                    .h(px(20.))
                    .items_center()
                    .when(d.write, |r| r.bg(gpui_kit::rgba(0xcca7_0010)))
                    .child(
                        div()
                            .w(px(60.))
                            .text_color(theme::description_foreground())
                            .child(d.index.to_string()),
                    )
                    .child(div().w(px(36.)).child(d.cpu.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!("trace-pc-{i}")))
                            .w(px(80.))
                            .text_color(theme::text_link())
                            .cursor_pointer()
                            .child(format!("{:08X}", d.pc))
                            .on_click(move |_, window, cx| {
                                super::disassembly::show(&cpu, pc, window, cx)
                            }),
                    )
                    .child(div().w(px(220.)).truncate().child(d.function.clone()))
                    .child(
                        div()
                            .w(px(44.))
                            .text_color(if d.write {
                                rgb(0xe8a030)
                            } else {
                                rgb(0x75beff)
                            })
                            .child(if d.write { "store" } else { "load" }),
                    )
                    .child(div().w(px(170.)).truncate().child(d.register.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!("trace-at-{i}")))
                            .w(px(80.))
                            .text_color(theme::text_link())
                            .cursor_pointer()
                            .child(format!("{:08X}", d.address))
                            .on_click(move |_, window, cx| {
                                super::memory::show(space.clone(), address, window, cx)
                            }),
                    )
                    .child(div().child(d.value.clone())),
            );
        }
        page.child(toolbar)
            .when_some(error, |p, e| p.child(div().px(px(12.)).pt(px(8.)).text_color(rgb(0xf48771)).child(e)))
            .when(count == 0 && !running, |p| {
                p.child(div().p(px(12.)).line_height(relative(1.5)).child(muted(
                    "Record, play the part of the game that uses the registers, then Stop: every load and store in the ranges is listed with the instruction that made it.".into(),
                )))
            })
            .when(count > 0, |p| p.child(table))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_range_as_typed() {
        let ps2: Vec<String> = PS2_TRACEABLE.iter().map(|s| s.to_string()).collect();
        let r = parse_range("iop 1f402016 3", &ps2).unwrap();
        assert_eq!(
            (r.space.as_str(), r.address, r.length),
            ("iop", 0x1f40_2016, 3)
        );
        assert_eq!(
            parse_range("ee 0x1000a000 0x100", &ps2).unwrap().length,
            0x100
        );
        assert_eq!(parse_range("ee 100", &ps2).unwrap().length, 4);
        assert!(parse_range("gs 0 4", &ps2).is_err());
        assert!(parse_range("ee zz", &ps2).is_err());
        // The Xbox traces its CPU's bus.
        assert!(parse_range("x86 80010000 4", &["x86".to_string()]).is_ok());
    }
}
