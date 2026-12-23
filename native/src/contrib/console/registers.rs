//! The Run side bar's Registers (`RegistersView`): every CPU's register groups while the console is paused, the CPU
//! that stopped first. CPUs and groups fold (its first group is open to begin with), and which are open is kept.
//! What a register's value says here and in Disassembly's registers pane: short, with the whole of it in a hover hint.

use std::collections::HashMap;

use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, component::tooltip::Tooltip, div,
    prelude::FluentBuilder, px, rgb,
};

use super::{State, cdp::pb, disassembly::grouped_hex, note, run_info::chevron, target, value_hex};
use crate::{base::storage, theme};

type Values = HashMap<String, pb::Value>;

/// A register's value as the lists show it.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Shown {
    /// Without the 32-bit groups that are zero in front ("00000090" for a 128-bit 90h).
    pub short: String,
    /// Every digit, in 32-bit groups.
    pub full: String,
    /// Whether it is another value than the one before.
    pub changed: bool,
}

fn without_leading_zeros(full: &str) -> &str {
    let mut short = full;
    while let Some(rest) = short.strip_prefix("00000000_") {
        short = rest;
    }
    short
}

pub(super) fn shown(
    register: &pb::Register,
    values: Option<&Values>,
    before: Option<&Values>,
) -> Shown {
    let Some(value) = values.and_then(|v| v.get(&register.id)) else {
        return Shown::default();
    };
    let full = grouped_hex(&value_hex(value, register.bits));
    Shown {
        short: without_leading_zeros(&full).to_owned(),
        changed: before
            .and_then(|b| b.get(&register.id))
            .is_some_and(|b| b != value),
        full,
    }
}

/// The hint over a register: its name and the whole value.
pub(super) fn tip(register: &pb::Register, shown: &Shown) -> SharedString {
    format!(
        "{}  {}{}",
        register.name,
        shown.full,
        if shown.changed { "  (changed)" } else { "" }
    )
    .into()
}

/// The CPUs with the one that stopped first; the others keep their order.
fn stopped_first<'a>(cpus: &'a [pb::Cpu], stopped: &str) -> Vec<&'a pb::Cpu> {
    let mut cpus: Vec<_> = cpus.iter().collect();
    cpus.sort_by_key(|c| c.id != stopped);
    cpus
}

pub(super) fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let Some(c) = target::console(cx).filter(|c| c.state == State::Connected) else {
        return note("Start or attach to an emulator to see its registers.");
    };
    let Some(d) = c.description.as_ref() else {
        return note("Reading the console…");
    };
    let Some(paused) = c.paused.as_ref() else {
        return note("Pause to see the registers.");
    };
    let mut list = div().flex().flex_col().pb(px(8.));
    for (ix, cpu) in stopped_first(&d.cpus, &paused.cpu).into_iter().enumerate() {
        let key = format!("run.registers.{}", cpu.id);
        let open = storage::get_bool(&key, ix == 0);
        list = list.child(
            div()
                .id(SharedString::from(key.clone()))
                .h(px(22.))
                .flex()
                .flex_none()
                .items_center()
                .pl(px(6.))
                .pr(px(12.))
                .gap(px(4.))
                .hover(|s| s.bg(theme::list_hover()))
                .child(chevron(open))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(cpu.name.clone()),
                )
                .children(paused.pcs.get(&cpu.id).map(|pc| {
                    div()
                        .flex_none()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(12.))
                        .text_color(rgb(0xdcdcaa))
                        .child(format!("{pc:08x}"))
                }))
                .on_click(move |_, _, cx| {
                    storage::set(&key, !open);
                    cx.refresh_windows();
                }),
        );
        if !open {
            continue;
        }
        for (ix, group) in cpu.register_groups.iter().enumerate() {
            let key = format!("run.registers.{}.{}", cpu.id, group.id);
            let open = storage::get_bool(&key, ix == 0);
            list = list.child(
                div()
                    .id(SharedString::from(key.clone()))
                    .h(px(20.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .pl(px(14.))
                    .gap(px(4.))
                    .text_size(px(11.))
                    .text_color(theme::description_foreground())
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(chevron(open))
                    .child(group.name.to_uppercase())
                    .on_click(move |_, _, cx| {
                        storage::set(&key, !open);
                        cx.refresh_windows();
                    }),
            );
            if !open {
                continue;
            }
            let values = c.registers.get(&cpu.id);
            let before = c.registers_previous.get(&cpu.id);
            list = list.children(group.registers.iter().map(|r| {
                let value = shown(r, values, before);
                let tip = tip(r, &value);
                div()
                    .id(SharedString::from(format!("reg-{}-{}", cpu.id, r.id)))
                    .h(px(18.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .pl(px(16.))
                    .pr(px(4.))
                    .gap(px(6.))
                    .font_family(theme::MONO_FONT)
                    // A whole 128-bit value fits the side bar's own width at this size.
                    .text_size(px(11.5))
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(
                        div()
                            .min_w(px(34.))
                            .flex_none()
                            .text_color(rgb(0x9cdcfe))
                            .child(r.name.clone()),
                    )
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .when(value.changed, |d| d.text_color(rgb(0xf48771)))
                            .child(value.short),
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            }));
        }
    }
    list.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn register(bits: u32) -> pb::Register {
        pb::Register {
            id: "v0".into(),
            name: "v0".into(),
            bits,
            ..Default::default()
        }
    }

    fn value(n: u128) -> Values {
        let value = pb::Value {
            bytes: n.to_le_bytes().to_vec(),
            u64: None,
        };
        HashMap::from([("v0".to_owned(), value)])
    }

    #[test]
    fn drops_only_whole_zero_groups_in_front() {
        let show = |n, bits| shown(&register(bits), Some(&value(n)), None);
        let small = show(0x90, 128);
        assert_eq!(small.short, "00000090");
        assert_eq!(small.full, "00000000_00000000_00000000_00000090");
        assert_eq!(show(0, 128).short, "00000000");
        assert_eq!(show(0xffff_ffff_8000_1234, 128).short, "FFFFFFFF_80001234");
        // A zero group inside is part of the number.
        assert_eq!(
            show(0xe_0000_0000_7000_02e0, 128).short,
            "0000000E_00000000_700002E0"
        );
        assert_eq!(show(0x3f80_0000 << 96, 128).short.len(), 35);
        assert_eq!(show(0x12, 16).short, "0012");
    }

    #[test]
    fn tells_what_changed() {
        let r = register(32);
        let (one, two) = (value(1), value(2));
        assert!(shown(&r, Some(&two), Some(&one)).changed);
        assert!(!shown(&r, Some(&one), Some(&one)).changed);
        // Nothing read before is no change, and nothing read now has no text.
        assert!(!shown(&r, Some(&one), None).changed);
        assert_eq!(shown(&r, None, Some(&one)), Shown::default());
    }

    #[test]
    fn puts_the_cpu_that_stopped_first() {
        let cpus = ["ee", "iop", "vu1"].map(|id| pb::Cpu {
            id: id.into(),
            ..Default::default()
        });
        let ids = |stopped| -> Vec<String> {
            stopped_first(&cpus, stopped)
                .into_iter()
                .map(|c| c.id.clone())
                .collect()
        };
        assert_eq!(ids("iop"), ["iop", "ee", "vu1"]);
        assert_eq!(ids(""), ["ee", "iop", "vu1"]);
    }
}
