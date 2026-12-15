//! The Run side bar's Memory Map and Modules (`web/src/contrib/console/debugViews.tsx`, `MemoryMapView` and
//! `ModulesView`): each memory space the target describes, its regions and their I/O registers as a tree, and the
//! loaded modules. A click shows the place in Memory (a module: its code in Disassembly).

use std::collections::HashSet;

use gpui_kit::{
    AnyElement, App, Global, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, component::menu::ContextMenuExt,
    component::menu::PopupMenuItem, component::tooltip::Tooltip, div, prelude::FluentBuilder, px,
    relative,
};

use super::{State, cdp::pb, memory, note, target};
use crate::{
    base::icons::{self, Glyph, icon},
    platform::contributions::{self, View},
    theme,
    workbench::parts,
};

/// Which spaces and regions of the map are open, by path ("ee", "ee/2/0").
#[derive(Default)]
struct Open(HashSet<String>);

impl Global for Open {}

fn is_open(cx: &App, key: &str) -> bool {
    cx.try_global::<Open>().is_some_and(|o| o.0.contains(key))
}

fn toggle(key: String, cx: &mut App) {
    let open = &mut cx.default_global::<Open>().0;
    if !open.remove(&key) {
        open.insert(key);
    }
    cx.refresh_windows();
}

/// Hex digits for a space's addresses: enough for its last one, at least 4.
pub(super) fn address_digits(end: u64) -> usize {
    (format!("{:x}", end.max(1)).len()).max(4)
}

/// The I/O registers listed in a region and those inside it.
pub(super) fn register_count(region: &pb::Region) -> (usize, usize) {
    region.children.iter().map(register_count).fold(
        (
            region.io_registers.len(),
            region
                .io_registers
                .iter()
                .filter(|r| !r.fields.is_empty())
                .count(),
        ),
        |(a, b), (c, d)| (a + c, b + d),
    )
}

fn twisty(id: SharedString, nested: bool, open: bool, key: String) -> AnyElement {
    if !nested {
        return div().w(px(16.)).flex_none().into_any_element();
    }
    div()
        .id(id)
        .w(px(16.))
        .flex_none()
        .flex()
        .justify_center()
        .child(icon(
            if open {
                icons::CHEVRON_DOWN
            } else {
                icons::CHEVRON_RIGHT
            },
            px(14.),
        ))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(key.clone(), cx);
        })
        .into_any_element()
}

/// One row: indent, twisty, icon, name, a muted count and the address at the right; a click shows `address` in
/// Memory.
#[allow(clippy::too_many_arguments)]
fn row(
    key: &str,
    depth: usize,
    nested: bool,
    glyph: Option<Glyph>,
    name: String,
    count: Option<String>,
    address: Option<String>,
    tip: String,
    show: (String, u64, u64),
    cx: &App,
) -> AnyElement {
    let open = is_open(cx, key);
    let (space, at, length) = show;
    let menu_show = (space.clone(), at);
    // A block or register on a traced bus: Trace Accesses records the instructions that touch it.
    let trace = (length > 0 && super::access_trace::can_trace(cx, &space)).then(|| {
        super::access_trace::TraceRange {
            space: space.clone(),
            address: at,
            length,
            name: format!("{name} ({space} {at:08X}+{length})"),
        }
    });
    parts::list_row(SharedString::from(format!("map-{key}")), false, false)
        .pl(px(8. + depth as f32 * 12.))
        .gap(px(4.))
        .child(twisty(
            SharedString::from(format!("map-twisty-{key}")),
            nested,
            open,
            key.to_owned(),
        ))
        .when_some(glyph, |d, g| d.child(icon(g, px(14.))))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .overflow_hidden()
                .text_ellipsis()
                .child(name),
        )
        .when_some(count, |d, c| {
            d.child(
                div()
                    .text_size(px(11.))
                    .text_color(theme::description_foreground())
                    .child(c),
            )
        })
        .when_some(address, |d, a| {
            d.child(
                div()
                    .flex_none()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(12.))
                    .text_color(theme::description_foreground())
                    .child(a),
            )
        })
        .when(!tip.is_empty(), |d| {
            let tip: SharedString = tip.into();
            d.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        })
        .on_click(move |_, window, cx| memory::show(space.clone(), at, window, cx))
        .context_menu(move |menu, _, _| {
            let (space, at) = menu_show.clone();
            let menu = menu.item(
                PopupMenuItem::new("Show in Memory")
                    .on_click(move |_, window, cx| memory::show(space.clone(), at, window, cx)),
            );
            match trace.clone() {
                Some(range) => menu.item(PopupMenuItem::new("Trace Accesses").on_click(
                    move |_, window, cx| super::access_trace::trace(range.clone(), window, cx),
                )),
                None => menu,
            }
        })
        .into_any_element()
}

fn region_rows(
    space: &str,
    region: &pb::Region,
    key: String,
    depth: usize,
    digits: usize,
    out: &mut Vec<AnyElement>,
    cx: &App,
) {
    let nested = !region.children.is_empty() || !region.io_registers.is_empty();
    let (registers, with_fields) = register_count(region);
    let mapped = (registers > 0).then(|| {
        format!(
            "{registers} register{}, {with_fields} with fields",
            if registers == 1 { "" } else { "s" }
        )
    });
    let mirror = region
        .mirror_of
        .as_ref()
        .map(|m| format!("mirror of {}", m.space));
    let tip = [
        Some(region.description.clone()),
        Some(region.view.clone()),
        mirror,
        mapped,
    ]
    .into_iter()
    .flatten()
    .filter(|t| !t.is_empty())
    .collect::<Vec<_>>()
    .join(" · ");
    out.push(row(
        &key,
        depth,
        nested,
        None,
        region.name.clone(),
        (registers > 0).then(|| registers.to_string()),
        Some(format!("{:0digits$x}", region.start)),
        tip,
        (space.to_owned(), region.start, region.length),
        cx,
    ));
    if !is_open(cx, &key) {
        return;
    }
    for (i, child) in region.children.iter().enumerate() {
        region_rows(
            space,
            child,
            format!("{key}/{i}"),
            depth + 1,
            digits,
            out,
            cx,
        );
    }
    for register in &region.io_registers {
        let fields = register
            .fields
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let tip = [
            register.description.clone(),
            format!("{}-bit", register.bits),
            fields,
        ]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        out.push(row(
            &format!("{key}@{:x}", register.address),
            depth + 1,
            false,
            Some(icons::SYMBOL_FIELD),
            register.name.clone(),
            None,
            Some(format!("{:0digits$x}", register.address)),
            tip,
            (
                space.to_owned(),
                register.address,
                u64::from(register.bits.div_ceil(8)).max(1),
            ),
            cx,
        ));
    }
}

fn render_memory_map(_: &mut Window, cx: &mut App) -> AnyElement {
    let Some(d) = target::console(cx)
        .filter(|c| c.state == State::Connected)
        .and_then(|c| c.description.as_ref())
    else {
        return note("The memory map shows here while an emulator is connected.");
    };
    let mut rows = Vec::new();
    for space in &d.spaces {
        let key = space.id.clone();
        let digits = address_digits(space.base + space.size.saturating_sub(1));
        let kind = if space.kind == pb::SpaceKind::CpuBus as i32 {
            icons::SYMBOL_NAMESPACE
        } else {
            icons::DATABASE
        };
        let tip = format!(
            "{} · {} bytes{}",
            space.id,
            thousands(space.size),
            if space.writable { "" } else { " · read-only" }
        );
        rows.push(row(
            &key,
            0,
            !space.regions.is_empty(),
            Some(kind),
            space.name.clone(),
            None,
            None,
            tip,
            (space.id.clone(), space.base, 0),
            cx,
        ));
        if is_open(cx, &key) {
            for (i, region) in space.regions.iter().enumerate() {
                region_rows(
                    &space.id,
                    region,
                    format!("{key}/{i}"),
                    1,
                    digits,
                    &mut rows,
                    cx,
                );
            }
        }
    }
    div()
        .flex()
        .flex_col()
        .pb(px(4.))
        .children(rows)
        .into_any_element()
}

fn render_modules(_: &mut Window, cx: &mut App) -> AnyElement {
    let Some(c) = target::console(cx).filter(|c| c.state == State::Connected) else {
        return note("Loaded modules show here while an emulator is connected.");
    };
    let Some(d) = c.description.as_ref() else {
        return note("Reading the console…");
    };
    if !target::has_capability(cx, "modules") {
        return note("This emulator does not list its modules.");
    }
    if c.modules.is_empty() {
        return note("No modules are loaded yet.");
    }
    let rows = c.modules.iter().enumerate().map(|(i, m)| {
        let text = m
            .sections
            .iter()
            .find(|s| s.name == "text")
            .or(m.sections.first())
            .and_then(|s| s.range.as_ref())
            .map(|r| r.address);
        let cpu = d.cpus.iter().find(|c| c.id == m.cpu);
        let digits = (cpu.map(|c| c.address_bits).unwrap_or(32).div_ceil(4) as usize).max(4);
        let sizes = m
            .sections
            .iter()
            .map(|s| {
                format!(
                    "{} {} bytes",
                    s.name,
                    thousands(s.range.as_ref().map(|r| r.length).unwrap_or(0))
                )
            })
            .collect::<Vec<_>>()
            .join(" · ");
        let tip: SharedString = format!(
            "{} {} on {} · {sizes}",
            m.name,
            m.version,
            cpu.map(|c| c.name.as_str()).unwrap_or(&m.cpu)
        )
        .into();
        let cpu_id = m.cpu.clone();
        parts::list_row(SharedString::from(format!("module-{i}")), false, false)
            .pl(px(12.))
            .child(icon(icons::PACKAGE, px(14.)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .flex()
                    .gap(px(6.))
                    .child(m.name.clone())
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child(m.version.clone()),
                    ),
            )
            .when_some(text, |d, a| {
                d.child(
                    div()
                        .flex_none()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(12.))
                        .text_color(theme::description_foreground())
                        .child(format!("{a:0digits$x}")),
                )
            })
            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
            .on_click(move |_, window, cx| {
                if let Some(a) = text {
                    super::disassembly::show(&cpu_id, a, window, cx);
                }
            })
    });
    div()
        .flex()
        .flex_col()
        .pb(px(4.))
        .line_height(relative(1.4))
        .children(rows.collect::<Vec<_>>())
        .into_any_element()
}

/// 33554432 as "33,554,432".
pub(super) fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub fn activate(cx: &mut App) {
    contributions::register_view(
        cx,
        View::new("console.memoryMap", "run", "Memory Map", render_memory_map)
            .order(3)
            .collapsed(),
    );
    contributions::register_view(
        cx,
        View::new("console.modules", "run", "Modules", render_modules)
            .order(4)
            .collapsed(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_thousands_and_digits() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(33_554_432), "33,554,432");
        assert_eq!(address_digits(0x1ff_ffff), 7);
        assert_eq!(address_digits(0xff), 4);
    }

    #[test]
    fn counts_registers_in_nested_regions() {
        let reg = |fields: usize| pb::IoRegister {
            fields: vec![pb::Bitfield::default(); fields],
            ..Default::default()
        };
        let region = pb::Region {
            io_registers: vec![reg(2), reg(0)],
            children: vec![pb::Region {
                io_registers: vec![reg(1)],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(register_count(&region), (3, 2));
    }
}
