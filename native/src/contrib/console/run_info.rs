//! What the Emulator view says about the target under its controls (`web/src/contrib/console/console.tsx`,
//! `TargetView`): the loaded game with its cover, serial, region and hash; then, folded until they are wanted, the
//! memory regions as buttons (code opens in Disassembly, as Code Designer's regions did, data in Memory), the CPUs
//! with where each is paused, and the devices: screens, controller ports and storage.

use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, component::tooltip::Tooltip, div, img,
    prelude::FluentBuilder, px, rgb, rgba,
};

use super::{
    cdp::pb,
    game_art::{self, CASE_ASPECT, Cover, Game},
    memory,
    target::Console,
};
use crate::{
    base::{
        icons::{self, Glyph, icon16},
        storage,
    },
    theme,
};

/// "32 MiB", "16 KiB", "512 B".
pub(super) fn format_size(n: u64) -> String {
    const GIB: u64 = 1 << 30;
    const MIB: u64 = 1 << 20;
    let trim = |v: f64| {
        let s = format!("{v:.1}");
        s.strip_suffix(".0").map(str::to_owned).unwrap_or(s)
    };
    if n >= GIB && n.is_multiple_of(GIB) {
        format!("{} GiB", n / GIB)
    } else if n >= MIB {
        format!("{} MiB", trim(n as f64 / MIB as f64))
    } else if n >= 1024 {
        format!("{} KiB", trim(n as f64 / 1024.))
    } else {
        format!("{n} B")
    }
}

fn flatten(regions: &[pb::Region]) -> Vec<&pb::Region> {
    regions
        .iter()
        .flat_map(|r| std::iter::once(r).chain(flatten(&r.children)))
        .collect()
}

/// Where to disassemble a space (`regionCode.ts`): the CPU whose code it is and the address of its start there, or
/// the CPU's PC when that is inside it. None when no CPU runs code from it (VU memory, video RAM).
pub(super) fn code_view_of(
    space: &pb::MemorySpace,
    d: &pb::TargetDescription,
    pcs: Option<&std::collections::HashMap<String, u64>>,
) -> Option<(String, u64)> {
    for cpu in &d.cpus {
        let Some(code) = d.spaces.iter().find(|s| s.id == cpu.code_space) else {
            continue;
        };
        let pc = pcs.and_then(|p| p.get(&cpu.id)).copied();
        if code.id == space.id {
            let first = flatten(&code.regions).first().map(|r| r.start);
            return Some((cpu.id.clone(), pc.or(first).unwrap_or(code.base)));
        }
        // The first view of the space on the CPU's bus (the cached one comes first).
        if let Some(view) = flatten(&code.regions)
            .into_iter()
            .find(|r| r.mirror_of.as_ref().is_some_and(|m| m.space == space.id))
        {
            let inside = pc.is_some_and(|pc| pc >= view.start && pc < view.start + view.length);
            return Some((
                cpu.id.clone(),
                if inside {
                    pc.unwrap_or(view.start)
                } else {
                    view.start
                },
            ));
        }
    }
    None
}

/// The arrow in front of something that folds.
pub(super) fn chevron(open: bool) -> impl IntoElement {
    icon16(if open {
        icons::CHEVRON_DOWN
    } else {
        icons::CHEVRON_RIGHT
    })
}

/// A part of the Emulator view under a header that folds it: closed to begin with, then as it was left. `count` is
/// how many things are in it.
pub(super) fn fold(
    key: &'static str,
    title: &'static str,
    count: usize,
    content: impl FnOnce() -> AnyElement,
) -> AnyElement {
    let open = storage::get_bool(key, false);
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .id(key)
                .h(px(22.))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.))
                .pl(px(10.))
                .pr(px(20.))
                .text_size(px(11.))
                .text_color(theme::description_foreground())
                .hover(|s| s.bg(theme::list_hover()))
                .child(chevron(open))
                .child(
                    div()
                        .flex_1()
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .child(title.to_uppercase()),
                )
                .child(count.to_string())
                .on_click(move |_, _, cx| {
                    storage::set(key, !open);
                    cx.refresh_windows();
                }),
        )
        .when(open, |d| d.child(content()))
        .into_any_element()
}

fn section(title: &'static str) -> impl IntoElement {
    div()
        .pt(px(8.))
        .pb(px(2.))
        .px(px(20.))
        .text_size(px(11.))
        .font_weight(gpui_kit::FontWeight::BOLD)
        .text_color(theme::description_foreground())
        .child(title.to_uppercase())
}

fn info_row(
    id: SharedString,
    glyph: Glyph,
    name: String,
    right: Option<(String, bool)>,
    tip: String,
) -> AnyElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .py(px(1.))
        .px(px(20.))
        .text_size(px(12.5))
        .child(icon16(glyph))
        .child(
            div()
                .min_w(px(0.))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(name),
        )
        .when_some(right, |d, (text, pc)| {
            d.child(div().flex_1()).child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .when(pc, |d| {
                        d.font_family(theme::MONO_FONT).text_color(rgb(0xdcdcaa))
                    })
                    .when(!pc, |d| d.text_color(theme::description_foreground()))
                    .child(text),
            )
        })
        .when(!tip.is_empty(), |d| {
            let tip: SharedString = tip.into();
            d.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        })
        .into_any_element()
}

/// A game's cover `width` wide (its initials on a case while there is no picture).
pub(super) fn cover_box_sized(cover: Cover, title: &str, width: f32) -> AnyElement {
    let initials_size = (width / 5.).clamp(9., 28.);
    let (picture, aspect) = match cover {
        Cover::Ready(image, aspect) => (Some(image), aspect),
        _ => (None, CASE_ASPECT),
    };
    div()
        .relative()
        .flex_none()
        .w(px(width))
        .h(px(width / aspect))
        .rounded(px(3.))
        .overflow_hidden()
        .bg(rgb(0x222b3d))
        .map(|d| match picture {
            Some(image) => d.child(img(image).size_full()),
            None => d.flex().items_center().justify_center().child(
                div()
                    .text_size(px(initials_size))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(rgba(0xffffff8c))
                    .child(game_art::initials(title)),
            ),
        })
        .into_any_element()
}

fn badge(text: String) -> impl IntoElement {
    div()
        .px(px(6.))
        .rounded(px(3.))
        .bg(rgb(0x0e639c))
        .text_color(rgb(0xffffff))
        .text_size(px(11.))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .line_height(px(16.))
        .child(text)
}

/// The loaded game as the card shows it: title (the emulator's, else the game list's, else the serial) and region.
struct Shown {
    game: Game,
    title: String,
    region: String,
}

fn shown(d: &pb::TargetDescription) -> Option<Shown> {
    let system_id = d.system.as_ref().map(|s| s.id.clone()).unwrap_or_default();
    let g = d
        .game
        .as_ref()
        .filter(|g| !g.title.is_empty() || !g.serial.is_empty())?;
    let known = game_art::known_game(&system_id, &g.serial);
    let title = [
        g.title.as_str(),
        known.map(|k| k.title.as_str()).unwrap_or(""),
        g.serial.as_str(),
    ]
    .into_iter()
    .find(|t| !t.is_empty())
    .unwrap_or("")
    .to_owned();
    let region = if g.region.is_empty() {
        known.map(|k| k.region.clone()).unwrap_or_default()
    } else {
        g.region.clone()
    };
    Some(Shown {
        game: Game {
            system: system_id,
            serial: g.serial.clone(),
            title: title.clone(),
            file: g.path.clone(),
        },
        title,
        region,
    })
}

/// The loaded game, by the title the card shows it with.
pub(super) fn loaded_game(cx: &App) -> Option<Game> {
    super::target::description(cx)
        .and_then(shown)
        .map(|s| s.game)
}

/// The loaded game's cover (looked for the first time it is asked for).
pub(super) fn loaded_cover(cx: &mut App) -> Cover {
    match loaded_game(cx) {
        Some(game) => game_art::cover(cx, &game),
        None => Cover::None,
    }
}

/// The card: the loaded game (cover, title, serial, region, hash) and the emulator. The view's own title is the system.
pub(super) fn game_card(c: &Console, d: &pb::TargetDescription, cover: Cover) -> AnyElement {
    let game = shown(d);
    let hello = c
        .hello
        .as_ref()
        .map(|h| format!("{} {}", h.emulator_name, h.emulator_version))
        .unwrap_or_default();
    let address = c.address.clone().unwrap_or_default();
    let body = match &game {
        Some(Shown {
            game: g,
            title,
            region,
        }) => {
            let (title, region) = (title.clone(), region.clone());
            let sha1 = d.game.as_ref().map(|g| g.sha1.clone()).unwrap_or_default();
            div()
                .flex()
                .gap(px(10.))
                .items_start()
                .child(cover_box_sized(cover, &title, 44.))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(4.))
                                .when(!g.serial.is_empty(), |d| d.child(badge(g.serial.clone())))
                                .when(!region.is_empty(), |d| d.child(badge(region)))
                                .when(!sha1.is_empty(), |d| {
                                    let tip: SharedString = format!("SHA-1 {sha1}").into();
                                    d.child(
                                        div()
                                            .id("game-sha1")
                                            .font_family(theme::MONO_FONT)
                                            .text_size(px(11.))
                                            .text_color(theme::description_foreground())
                                            .child(
                                                sha1.chars()
                                                    .take(8)
                                                    .collect::<String>()
                                                    .to_uppercase(),
                                            )
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(tip.clone()).build(w, cx)
                                            }),
                                    )
                                }),
                        ),
                )
                .into_any_element()
        }
        None => div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(icon16(icons::GAME))
            .child("No game loaded")
            .into_any_element(),
    };
    div()
        .mx(px(10.))
        .mb(px(4.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme::widget_border())
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(body)
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(11.))
                .text_color(theme::description_foreground())
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .child(format!("{hello} · {address}")),
        )
        .into_any_element()
}

/// The memory regions as buttons, two to a row: code opens in Disassembly, data in Memory; a code region's small
/// button opens its bytes in Memory.
pub(super) fn regions(c: &Console, d: &pb::TargetDescription) -> AnyElement {
    let pcs = c.paused.as_ref().map(|p| &p.pcs);
    let buttons = d.spaces.iter().map(|space| {
        let code = code_view_of(space, d, pcs);
        let kind = pb::SpaceKind::try_from(space.kind)
            .map(|k| {
                k.as_str_name()
                    .trim_start_matches("SPACE_KIND_")
                    .to_lowercase()
                    .replace('_', " ")
            })
            .unwrap_or_default();
        let about = format!(
            "{} · {} · {} · {kind}{}",
            space.name,
            format_size(space.size),
            space.id,
            if space.writable { "" } else { " · read-only" }
        );
        let tip: SharedString = match &code {
            Some((cpu, at)) => {
                let cpu_name = d
                    .cpus
                    .iter()
                    .find(|c| &c.id == cpu)
                    .map(|c| c.name.as_str())
                    .unwrap_or(cpu);
                format!("{about}\nClick: Disassembly ({cpu_name} at {at:x})")
            }
            None => format!("{about}\nClick: Memory"),
        }
        .into();
        let glyph = if code.is_some() {
            icons::SYMBOL_MISC
        } else if space.kind == pb::SpaceKind::CpuBus as i32 {
            icons::SYMBOL_NAMESPACE
        } else {
            icons::DATABASE
        };
        let (open_space, memory_space) = (space.id.clone(), space.id.clone());
        let base = space.base;
        let name = space.name.clone();
        let memory_tip: SharedString = format!("Open {name} in Memory (bytes)").into();
        div()
            .id(SharedString::from(format!("region-{}", space.id)))
            .group(SharedString::from(format!("region-{}", space.id)))
            .flex()
            .items_center()
            .min_w(px(0.))
            .h(px(28.))
            .pr(px(2.))
            .rounded(px(4.))
            .border_1()
            .border_color(theme::panel_border())
            .bg(theme::editor_widget_bg())
            .hover(|s| s.border_color(theme::focus_border()))
            .child(
                div()
                    .id(SharedString::from(format!("region-open-{}", space.id)))
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .pl(px(8.))
                    .pr(px(6.))
                    .text_size(px(12.))
                    .child(icon16(glyph))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(name),
                    )
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .on_click(move |_, window, cx| match &code {
                        Some((cpu, at)) => super::disassembly::show(cpu, *at, window, cx),
                        None => memory::show(open_space.clone(), base, window, cx),
                    }),
            )
            .when(code_view_of(space, d, pcs).is_some(), |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("region-memory-{}", space.id)))
                        .flex_none()
                        .size(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .opacity(0.6)
                        .hover(|s| s.opacity(1.).bg(theme::toolbar_hover()))
                        .child(icon16(icons::DATABASE))
                        .tooltip(move |w, cx| Tooltip::new(memory_tip.clone()).build(w, cx))
                        .on_click(move |_, window, cx| {
                            memory::show(memory_space.clone(), base, window, cx)
                        }),
                )
            })
    });
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .grid()
                .grid_cols(2)
                .gap(px(6.))
                .pt(px(4.))
                .pb(px(8.))
                .px(px(12.))
                .children(buttons.collect::<Vec<_>>()),
        )
        .into_any_element()
}

/// The CPUs, with where each is while paused; then the screens, controller ports and storage.
pub(super) fn machine(c: &Console, d: &pb::TargetDescription) -> AnyElement {
    let pcs = c.paused.as_ref().map(|p| &p.pcs);
    let cpus = d.cpus.iter().map(|cpu| {
        let tip = if cpu.capabilities.is_empty() {
            cpu.isa.clone()
        } else {
            format!("{}\n{}", cpu.isa, cpu.capabilities.join(", "))
        };
        info_row(
            SharedString::from(format!("cpu-{}", cpu.id)),
            icons::CHIP,
            cpu.name.clone(),
            pcs.and_then(|p| p.get(&cpu.id))
                .map(|pc| (format!("{pc:x}"), true)),
            tip,
        )
    });
    let screens = d.screens.iter().map(|s| {
        info_row(
            SharedString::from(format!("screen-{}", s.id)),
            icons::DEVICE_DESKTOP,
            s.name.clone(),
            Some((format!("{}×{}", s.width, s.height), false)),
            String::new(),
        )
    });
    let ports = d.input_ports.iter().map(|p| {
        let device = p
            .devices
            .iter()
            .find(|x| x.id == p.current_device)
            .map(|x| x.name.clone())
            .unwrap_or_else(|| "empty".into());
        info_row(
            SharedString::from(format!("port-{}", p.id)),
            icons::GAME,
            p.name.clone(),
            Some((device, false)),
            String::new(),
        )
    });
    let storage = d.storage.iter().map(|s| {
        let inserted = s
            .current
            .as_ref()
            .map(|m| m.path.rsplit(['\\', '/']).next().unwrap_or("").to_owned())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "empty".into());
        info_row(
            SharedString::from(format!("storage-{}", s.id)),
            icons::SAVE,
            s.name.clone(),
            Some((inserted, false)),
            s.current
                .as_ref()
                .map(|m| m.path.clone())
                .unwrap_or_default(),
        )
    });
    div()
        .flex()
        .flex_col()
        .pb(px(10.))
        .child(section("CPUs"))
        .children(cpus.collect::<Vec<_>>())
        .child(section("Devices"))
        .children(screens.collect::<Vec<_>>())
        .children(ports.collect::<Vec<_>>())
        .children(storage.collect::<Vec<_>>())
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_sizes_as_the_web_build() {
        assert_eq!(format_size(32 << 20), "32 MiB");
        assert_eq!(format_size(1 << 30), "1 GiB");
        assert_eq!(format_size(16 << 10), "16 KiB");
        assert_eq!(format_size(1536), "1.5 KiB");
        assert_eq!(format_size(512), "512 B");
    }

    #[test]
    fn finds_where_a_space_is_code() {
        let region = |start: u64, length: u64, mirror: Option<&str>| pb::Region {
            start,
            length,
            mirror_of: mirror.map(|s| pb::Address {
                space: s.into(),
                address: 0,
            }),
            ..Default::default()
        };
        let d = pb::TargetDescription {
            cpus: vec![pb::Cpu {
                id: "ee".into(),
                code_space: "ee".into(),
                ..Default::default()
            }],
            spaces: vec![
                pb::MemorySpace {
                    id: "ee".into(),
                    regions: vec![
                        region(0, 0x200_0000, Some("ee-ram")),
                        region(0x8000_0000, 0x200_0000, Some("ee-ram")),
                    ],
                    ..Default::default()
                },
                pb::MemorySpace {
                    id: "ee-ram".into(),
                    ..Default::default()
                },
                pb::MemorySpace {
                    id: "gs-vram".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let pcs = std::collections::HashMap::from([("ee".to_string(), 0x8010_0000u64)]);
        assert_eq!(code_view_of(&d.spaces[1], &d, None), Some(("ee".into(), 0)));
        assert_eq!(
            code_view_of(&d.spaces[0], &d, Some(&pcs)),
            Some(("ee".into(), 0x8010_0000))
        );
        assert_eq!(code_view_of(&d.spaces[2], &d, None), None);
    }
}
