//! Consoles (`web/src/contrib/console/console.tsx`, `debugViews.tsx`): Run and Debug for the emulator Studio
//! drives, over the Console Debug Protocol, with no server between: start an emulator from a launch configuration
//! (the user's, else the PS2 pack's) or attach to one, then pause, step, read registers and set breakpoints.

mod access_trace;
mod address_editor;
mod ai_cheats;
mod ai_code;
mod ai_labels;
mod ai_progress;
mod ai_studio;
mod breakpoints;
mod bridge;
pub mod cdp;
mod cds_language;
mod cheat_archive;
mod cheat_archive_model;
mod cheat_converter;
mod cheat_formats;
mod cheat_manager;
mod cheat_porter;
mod cheats;
mod cheats_view;
mod code_hunter;
mod code_porter;
mod compatibility;
mod conflicts;
mod consoles;
mod controller;
mod coverage;
mod data_formats;
mod debug_toolbar;
pub mod devices;
mod disasm_search;
mod disassembly;
#[cfg(test)]
mod fake;
mod game;
mod game_art;
mod hardware_map;
mod hook_wizard;
mod hooks;
mod input_map;
mod input_mix;
mod joker;
mod label_manager;
mod label_sets;
mod labels;
mod launch;
mod load_game;
mod map_views;
mod memory;
mod memory_diff;
mod memory_dump;
mod memory_edits;
mod mod_menu;
mod mod_menu_builder;
mod no_emulator;
mod run_info;
mod saved_addresses;
mod scanner;
mod setup;
mod signature_view;
mod signatures;
mod snapshot_views;
mod snapshots;
mod sound;
mod struct_finder;
mod structs;
pub mod target;
mod test_run;
mod test_runner;
pub mod workspace;
mod workspace_editor;

use std::rc::Rc;

use gpui_kit::component::menu::{ContextMenuExt, PopupMenuItem};
use gpui_kit::{
    AnyElement, App, AppContext, Focusable, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
    relative, rgb,
};

use crate::{
    base::icons::{self, Glyph, icon, icon16},
    platform::{
        commands::{self, Command},
        configuration::{self, Kind, Section, Setting},
        contributions::{self, Alignment, Location, StatusItem, View, ViewContainer},
        keybindings,
        menus::{self, MenuEntry},
    },
    theme,
    workbench::{self, parts, quick_input},
};
use cdp::pb;
use target::State;

// ── Settings (the web build registers these with its chat feature) ───────────

fn register_settings(cx: &mut App) {
    use serde_json::json;
    configuration::register(
        cx,
        Section {
            id: "console",
            title: "General Settings",
            order: 0,
            parent: Some(crate::contrib::packs::EMULATORS_SECTION),
            settings: vec![Setting::new(
                "console.launchConfigurations",
                Kind::Json,
                json!([]),
                "How emulators are started, as VS Code's launch.json: {name, program, args, cwd}. Placeholders: ${config:<setting>}, ${configFlag:<setting>:<flag>} (the flag when a checkbox setting is on), ${pickFile:<title>} (asks for a file), ${workspaceFolder}, and ${portFile}, where the emulator writes the port it debugs on (Ps2Emulator: --debug-server 0 --port-file ${portFile}). An argument left empty drops the flag before it. Until you set your own, the console packs' launch configurations are used.",
            )
            .order(1),
            Setting::new(
                "console.controllers",
                Kind::Json,
                json!({}),
                "Controller bindings per console and port, as Console Setup > Controllers saves them: {\"<console>\": {\"<port>\": {\"keyboard\": {\"KeyX\": \"cross\"}, \"gamepad\": {\"b0\": \"cross\", \"a0\": \"l-stick-x\"}}}}. Without one a port uses the defaults: arrows, X/C/Z/S, Q/E, 1/3, Enter and Right Shift on the keyboard, and the standard gamepad layout.",
            )
            .order(2),
            Setting::new(
                game_art::ARTWORK_FOLDERS,
                Kind::Json,
                json!([]),
                "Folders of your own box covers, per console, shown ahead of the game database and the pack's covers: [{\"console\": \"ps2\", \"folder\": \"D:\\\\Covers\\\\PS2\"}]. Images are found by the game's name as No-Intro writes it (\"Mario Kart DS (USA).jpg\", or with the punctuation as dashes, \"Mario-Kart-DS--USA-.jpg\"), matched against the game file's name or its title, or named by serial (\"SCUS-97275.png\", a DS game code \"AMCE.jpg\").",
            )
            .order(3),
            Setting::new(
                cheat_archive::ARCHIVE_SETTING,
                Kind::Json,
                json!([]),
                "Folders the Cheat Archive shows: folders of cheat text files (.txt, .cht, CMP and Code Designer cheat files), each subfolder a database, such as the CheatCodeArchive's Database folder.",
            )
            .order(3),
            Setting::new(
                debug_toolbar::LOCATION,
                Kind::Enum(vec![
                    ("docked", Some("In a row of its own above the editors while an emulator runs.")),
                    ("floating", Some("Floats over the top of the editor area while an emulator runs.")),
                    ("hidden", Some("Not shown: use the Run and Debug view, the Run menu or the keys.")),
                ]),
                json!("docked"),
                "Where the debug toolbar is: Continue/Pause, Step Over (F10), Step Into (F11), Step Out (Shift+F11), Reset, Controller and Stop.",
            )
            .order(4),
            Setting::new(
                "debug.focusEditorOnBreak",
                Kind::Boolean,
                json!(true),
                "When a breakpoint, watchpoint, exception or Run to Cursor stops the emulator, bring Disassembly forward at the program counter of the CPU that stopped, following it.",
            )
            .order(5),
            Setting::new(
                bridge::SETTING,
                Kind::Boolean,
                json!(true),
                "Serve the connected emulator to Code Designer's scripts (Debug Commands, the Mods folder) on 127.0.0.1:8765. Any program on this PC can use it to read and write the emulator's memory: turn it off when you run no scripts.",
            )
            .order(6)],
        },
    );
}

// ── The Emulator view (`TargetView`) ─────────────────────────────────────────

fn big_button(
    id: &'static str,
    glyph: Glyph,
    label: &'static str,
    enabled: bool,
    command: &'static str,
    (border, text): (u32, u32),
) -> impl IntoElement {
    div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .gap(px(4.))
        .flex_1()
        .h(px(28.))
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(border))
        .text_color(rgb(text))
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| {
            d.hover(|s| s.bg(gpui_kit::hsla(0., 0., 1., 0.08)))
        })
        .child(icon16(glyph).text_color(rgb(text)))
        .child(label)
        .tooltip(parts::command_tooltip(
            match command {
                "console.stepInto" => "Step: run one instruction",
                "console.stepOver" => "Step Over: one instruction, running over calls",
                "console.stepOut" => "Step Out: run until the function returns",
                _ => label,
            },
            command,
        ))
        .on_click(move |_, window, cx| {
            if enabled {
                commands::execute(command, window, cx)
            }
        })
}

/// The Emulator card's colours, as the web build's `.cd-status`: grey with no emulator, green while it runs, red
/// while paused, and amber while an AI is at work (the chat answering, an agent driving Studio).
struct CardLook {
    border: u32,
    top: u32,
    bottom: u32,
    dot: u32,
    word: u32,
    /// The big buttons' border and text.
    button: (u32, u32),
}

fn card_look(idle: bool, paused: bool, ai: bool) -> CardLook {
    if ai {
        CardLook {
            border: 0x7a5500,
            top: 0x3a2a0c,
            bottom: 0x2a1f0a,
            dot: 0xe8a030,
            word: 0xe8a030,
            button: (0x8a6414, 0xe8a030),
        }
    } else if idle {
        CardLook {
            border: 0x3c3c3c,
            top: 0x1f1f1f,
            bottom: 0x1f1f1f,
            dot: 0x8b8b8b,
            word: 0xcccccc,
            button: (0x3c3c3c, 0xcccccc),
        }
    } else if paused {
        CardLook {
            border: 0x7a2a2a,
            top: 0x3a1416,
            bottom: 0x2a1214,
            dot: 0xf14c4c,
            word: 0xf48771,
            button: (0xa33a3a, 0xf48771),
        }
    } else {
        CardLook {
            border: 0x2f6b2f,
            top: 0x173a1a,
            bottom: 0x132a15,
            dot: 0x89d185,
            word: 0x89d185,
            button: (0x3c8a3c, 0x89d185),
        }
    }
}

fn render_target(_: &mut Window, cx: &mut App) -> AnyElement {
    let cover = run_info::loaded_cover(cx);
    let Some(c) = target::console(cx) else {
        return idle_view(None, cx);
    };
    match c.state {
        State::Idle | State::Exited | State::Error => idle_view(c.error.clone(), cx),
        State::Launching => div()
            .px(px(20.))
            .py(px(10.))
            .text_color(theme::description_foreground())
            .child(format!("Starting {}…", c.name))
            .into_any_element(),
        State::Connected => {
            let Some(d) = c.description.as_ref() else {
                return div()
                    .px(px(20.))
                    .py(px(10.))
                    .child("Connected; reading the console…")
                    .into_any_element();
            };
            let paused = c.paused.as_ref();
            // Why it stopped, said so it does not read as a button ("after a step", not "step").
            let reason = paused
                .and_then(|p| pb::PauseReason::try_from(p.reason).ok())
                .map(|r| match r {
                    pb::PauseReason::Requested => "by request",
                    pb::PauseReason::Breakpoint => "at a breakpoint",
                    pb::PauseReason::Watchpoint => "at a watchpoint",
                    pb::PauseReason::Step => "after a step",
                    pb::PauseReason::RunTo => "at the cursor",
                    pb::PauseReason::FrameAdvance => "after a frame",
                    pb::PauseReason::Exception => "on an exception",
                    pb::PauseReason::GameLoaded => "game loaded",
                    pb::PauseReason::Unspecified => "",
                })
                .unwrap_or_default();
            let ai = crate::platform::activity::ai_active(cx);
            let look = card_look(false, paused.is_some(), ai);
            let launched = c.launched;
            // Where the CPU that stopped is ("ee bfc00010"), from the pause's program counters.
            let stopped_at = paused.and_then(|p| {
                let cpu = if p.cpu.is_empty() {
                    p.pcs.keys().next()?.clone()
                } else {
                    p.cpu.clone()
                };
                p.pcs.get(&cpu).map(|pc| format!("{cpu} {pc:08x}"))
            });
            let status = div()
                .m(px(10.))
                .p(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(rgb(look.border))
                .bg(gpui_kit::linear_gradient(
                    180.,
                    gpui_kit::linear_color_stop(rgb(look.top), 0.),
                    gpui_kit::linear_color_stop(rgb(look.bottom), 1.),
                ))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    // Wraps in a narrow side bar, so no button is cut off.
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(div().size(px(8.)).rounded_full().bg(rgb(look.dot)))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::BOLD)
                                .text_color(rgb(look.word))
                                .child(if paused.is_some() { "PAUSED" } else { "LIVE" }),
                        )
                        .when(ai, |d| {
                            d.child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(look.word))
                                    .child("AI at work"),
                            )
                        })
                        .child(
                            div()
                                .text_color(theme::description_foreground())
                                .child(reason),
                        )
                        .child(div().flex_1())
                        .child(
                            parts::action_button("console-game", icons::DEVICE_DESKTOP)
                                .tooltip(parts::command_tooltip("Game", "console.openGame"))
                                .on_click(|_, window, cx| {
                                    commands::execute("console.openGame", window, cx)
                                }),
                        )
                        .child(
                            parts::action_button("console-disassembly", icons::SYMBOL_MISC)
                                .tooltip(parts::command_tooltip(
                                    "Disassembly",
                                    "console.openDisassembly",
                                ))
                                .on_click(|_, window, cx| {
                                    commands::execute("console.openDisassembly", window, cx)
                                }),
                        )
                        .child(
                            parts::action_button("console-memory", icons::DATABASE)
                                .tooltip(parts::command_tooltip("Memory", "console.openMemory"))
                                .on_click(|_, window, cx| {
                                    commands::execute("console.openMemory", window, cx)
                                }),
                        )
                        .child(
                            parts::action_button("console-controller", icons::GAME)
                                .tooltip(parts::command_tooltip(
                                    "Controller: press buttons in the game, build Joker codes",
                                    "console.controller",
                                ))
                                .on_click(|_, window, cx| {
                                    commands::execute("console.controller", window, cx)
                                }),
                        )
                        .child(
                            parts::action_button("console-snapshots", icons::DEVICE_CAMERA)
                                .tooltip(parts::command_tooltip(
                                    "Snapshots: save memory and the screen, compare, restore, address history",
                                    "console.snapshotManager",
                                ))
                                .on_click(|_, window, cx| {
                                    commands::execute("console.snapshotManager", window, cx)
                                }),
                        )
                        .child(
                            parts::action_button("console-setup", icons::SETTINGS_GEAR)
                                .tooltip(parts::command_tooltip(
                                    "Console Setup: controllers, memory cards, accessories",
                                    "console.setup",
                                ))
                                .on_click(|_, window, cx| {
                                    commands::execute("console.setup", window, cx)
                                }),
                        )
                        .child(
                            parts::action_button("console-output", icons::OUTPUT)
                                .tooltip(parts::command_tooltip(
                                    "Emulator output",
                                    "console.showOutput",
                                ))
                                .on_click(|_, window, cx| {
                                    commands::execute("console.showOutput", window, cx)
                                }),
                        )
                        .child(
                            parts::action_button(
                                "console-stop",
                                if launched {
                                    icons::DEBUG_STOP
                                } else {
                                    icons::DEBUG_DISCONNECT
                                },
                            )
                            .tooltip(parts::command_tooltip(
                                if launched { "Stop" } else { "Disconnect" },
                                "console.stop",
                            ))
                            .on_click(|_, window, cx| {
                                commands::execute("console.stop", window, cx)
                            }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(if paused.is_some() {
                            big_button(
                                "console-resume",
                                icons::DEBUG_CONTINUE,
                                "Resume",
                                true,
                                "console.resume",
                                look.button,
                            )
                            .into_any_element()
                        } else {
                            big_button(
                                "console-pause",
                                icons::DEBUG_PAUSE,
                                "Pause",
                                true,
                                "console.pause",
                                look.button,
                            )
                            .into_any_element()
                        })
                        .child(big_button(
                            "console-over",
                            icons::DEBUG_STEP_OVER,
                            "Over",
                            paused.is_some(),
                            "console.stepOver",
                            look.button,
                        ))
                        .child(big_button(
                            "console-into",
                            icons::DEBUG_STEP_INTO,
                            "Step",
                            paused.is_some(),
                            "console.stepInto",
                            look.button,
                        ))
                        .child(big_button(
                            "console-out",
                            icons::DEBUG_STEP_OUT,
                            "Out",
                            paused.is_some(),
                            "console.stepOut",
                            look.button,
                        )),
                )
                .when_some(stopped_at, |d, at| {
                    d.child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(12.))
                            .text_color(theme::description_foreground())
                            .child(format!("Stopped at {at}")),
                    )
                });
            div()
                .flex()
                .flex_col()
                .child(status)
                .child(run_info::game_card(c, d, cover))
                .child(run_info::regions(c, d))
                .child(run_info::machine(c, d))
                .into_any_element()
        }
    }
}

fn idle_view(error: Option<String>, cx: &App) -> AnyElement {
    let ai = crate::platform::activity::ai_active(cx);
    let look = card_look(true, false, ai);
    div()
        .m(px(10.))
        .p(px(10.))
        .rounded(px(6.))
        .border_1()
        .border_color(rgb(look.border))
        .bg(gpui_kit::linear_gradient(
            180.,
            gpui_kit::linear_color_stop(rgb(look.top), 0.),
            gpui_kit::linear_color_stop(rgb(look.bottom), 1.),
        ))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().size(px(8.)).rounded_full().bg(rgb(look.dot)))
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .text_color(rgb(look.word))
                        .child("IDLE"),
                )
                .when(ai, |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(look.word))
                            .child("AI at work"),
                    )
                }),
        )
        .when_some(error, |d, e| {
            d.child(
                div()
                    .flex()
                    .gap(px(6.))
                    .line_height(relative(1.4))
                    .text_color(rgb(0xf48771))
                    .child(icon16(icons::ERROR).text_color(rgb(0xf48771)))
                    .child(e),
            )
        })
        .child(
            div()
                .line_height(relative(1.4))
                .text_color(theme::description_foreground())
                .child("Start an emulator from a launch configuration, or attach to one that is running."),
        )
        .child(parts::primary_button("console-start", "Start Emulator…").on_click(|_, window, cx| commands::execute("console.startConfiguration", window, cx)))
        .child(secondary_button("console-attach", "Attach…").on_click(|_, window, cx| commands::execute("console.attach", window, cx)))
        .into_any_element()
}

fn secondary_button(id: &'static str, label: &'static str) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .justify_center()
        .py(px(4.))
        .px(px(11.))
        .rounded(px(2.))
        .bg(theme::input_bg())
        .hover(|s| s.bg(theme::dropdown_border()))
        .child(label)
}

// ── Registers (`RegistersView`) ──────────────────────────────────────────────

/// A register value as hex of its width (little-endian bytes, most significant first in the text).
pub fn value_hex(value: &pb::Value, bits: u32) -> String {
    let digits = (bits as usize).div_ceil(4).max(1);
    // A value may come as its 64-bit number alone.
    let hex: String = match (value.bytes.is_empty(), value.u64) {
        (true, Some(n)) => format!("{n:x}"),
        _ => value
            .bytes
            .iter()
            .rev()
            .map(|b| format!("{b:02x}"))
            .collect(),
    };
    let padded = format!("{hex:0>digits$}");
    padded[padded.len() - digits..].to_owned()
}

fn render_registers(_: &mut Window, cx: &mut App) -> AnyElement {
    let Some(c) = target::console(cx).filter(|c| c.state == State::Connected) else {
        return note("Start or attach to an emulator to see its registers.");
    };
    let Some(d) = c.description.as_ref() else {
        return note("Reading the console…");
    };
    if c.paused.is_none() {
        return note("Pause to see the registers.");
    }
    let mut list = div().flex().flex_col().pb(px(8.));
    for cpu in &d.cpus {
        let values = c.registers.get(&cpu.id);
        let stopped = c.paused.as_ref().is_some_and(|p| p.cpu == cpu.id);
        list = list.child(
            div()
                .h(px(22.))
                .flex()
                .items_center()
                .pl(px(12.))
                .gap(px(6.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(cpu.name.clone())
                .when(stopped, |d| {
                    d.child(
                        div()
                            .text_size(px(11.))
                            .text_color(theme::description_foreground())
                            .child("stopped here"),
                    )
                }),
        );
        for group in &cpu.register_groups {
            list = list.child(
                div()
                    .pl(px(20.))
                    .pt(px(4.))
                    .text_size(px(11.))
                    .text_color(theme::description_foreground())
                    .child(group.name.to_uppercase()),
            );
            let rows = group.registers.iter().map(|r| {
                let text = values
                    .and_then(|v| v.get(&r.id))
                    .map(|v| value_hex(v, r.bits))
                    .unwrap_or_default();
                div()
                    .h(px(20.))
                    .flex()
                    .items_center()
                    .pl(px(20.))
                    .pr(px(12.))
                    .gap(px(12.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(12.))
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(
                        div()
                            .w(px(70.))
                            .flex_none()
                            .text_color(rgb(0x9cdcfe))
                            .child(r.name.clone()),
                    )
                    .child(div().overflow_hidden().whitespace_nowrap().child(text))
            });
            list = list.children(rows);
        }
    }
    list.into_any_element()
}

fn note(text: &'static str) -> AnyElement {
    div()
        .px(px(20.))
        .py(px(6.))
        .line_height(relative(1.4))
        .text_color(theme::description_foreground())
        .child(text)
        .into_any_element()
}

// ── Breakpoints (`BreakpointsView`) ──────────────────────────────────────────

fn render_breakpoints(_: &mut Window, cx: &mut App) -> AnyElement {
    let Some(c) = target::console(cx).filter(|c| c.state == State::Connected) else {
        return note("Start or attach to an emulator to set breakpoints.");
    };
    if c.breakpoints.is_empty() {
        return note("No breakpoints. Add one with the + above.");
    }
    let rows = c.breakpoints.iter().map(|b| {
        let id = b.id;
        let enabled = b.enabled;
        let details = breakpoints::details(b);
        let edited = b.clone();
        let kind = pb::BreakpointKind::try_from(b.kind)
            .map(|k| {
                k.as_str_name()
                    .trim_start_matches("BREAKPOINT_KIND_")
                    .to_lowercase()
            })
            .unwrap_or_default();
        let address = b
            .address
            .as_ref()
            .map(|a| format!("{}:{:08x}", a.space, a.address))
            .unwrap_or_default();
        let group: SharedString = format!("bp-{id}").into();
        parts::list_row(SharedString::from(format!("breakpoint-{id}")), false, false)
            .group(group.clone())
            .pl(px(12.))
            .child(
                div()
                    .id(SharedString::from(format!("bp-toggle-{id}")))
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .bg(theme::input_bg())
                    .border_1()
                    .border_color(theme::input_border())
                    .when(enabled, |d| d.child(icon(icons::CHECK, px(14.))))
                    .on_click(move |_, _, cx| target::set_breakpoint_enabled(id, !enabled, cx)),
            )
            .child(icon(icons::CIRCLE_FILLED, px(12.)).text_color(if enabled {
                rgb(0xe51400)
            } else {
                rgb(0x848484)
            }))
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(12.))
                    .child(address),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(theme::description_foreground())
                    .child(format!("{} {kind}", b.cpu)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.))
                    .text_color(theme::description_foreground())
                    .child(details),
            )
            .when(b.hits > 0, |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme::description_foreground())
                        .child(format!("{} hits", b.hits)),
                )
            })
            .child(
                parts::action_button(SharedString::from(format!("bp-remove-{id}")), icons::CLOSE)
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .on_click(move |_, _, cx| target::remove_breakpoint(id, cx)),
            )
            .context_menu(move |menu, _, cx| {
                breakpoints::edit_items(menu, &edited, cx).item(
                    PopupMenuItem::new("Remove Breakpoint")
                        .on_click(move |_, _, cx| target::remove_breakpoint(id, cx)),
                )
            })
    });
    div()
        .flex()
        .flex_col()
        .children(rows.collect::<Vec<_>>())
        .into_any_element()
}

// ── Commands ─────────────────────────────────────────────────────────────────

/// Opens a memory dump (EE RAM by default, from address 0; a different base as `path@0x...`) in Disassembly.
fn open_dump(path: std::path::PathBuf, window: &mut Window, cx: &mut App) {
    let text = path.display().to_string();
    let (file, base) = match text.rsplit_once('@') {
        Some((f, b)) if b.starts_with("0x") => (
            std::path::PathBuf::from(f),
            u64::from_str_radix(&b[2..], 16).ok(),
        ),
        _ => (path, None),
    };
    match memory_dump::open(&file, base, "ee", cx) {
        Ok(d) => disassembly::show(&d.id, memory_dump::start_address(&d), window, cx),
        Err(e) => crate::platform::output::log(
            cx,
            format!("[error] Open Memory Dump: {}: {e}", file.display()),
        ),
    }
}

fn show_run(cx: &mut App) {
    workbench::update(cx, |wb, cx| wb.show_sidebar_container("run", cx));
}

/// Start Emulator…: the launch configurations to pick from (one starts at once).
fn start_configuration(window: &mut Window, cx: &mut App) {
    let configs = launch::configurations(cx);
    match configs.len() {
        0 => crate::platform::output::log(
            cx,
            "[warning] Add a launch configuration in Settings (Emulators: Launch Configurations).",
        ),
        1 => launch::start(configs[0].clone(), window, cx),
        _ => {
            let items = configs
                .iter()
                .enumerate()
                .map(|(i, c)| quick_input::QuickPickItem {
                    label: c.name.clone().into(),
                    keys: None,
                    keywords: vec![],
                    run: commands::RunCommand::with_arg(
                        "console.startConfigurationAt",
                        i.to_string(),
                    ),
                })
                .collect();
            quick_input::show("Start which emulator?", items, window, cx);
        }
    }
}

/// Brings Disassembly forward at the program counter when a breakpoint, watchpoint, exception or Run to Cursor
/// stops the target (not a pause you asked for or a step), as VS Code opens the line a breakpoint stopped on.
pub fn reveal_on_break(pause: &pb::PauseInfo, cx: &mut App) {
    use pb::PauseReason as R;
    // A code test run stops the game where its code ends: that is the test's, not a break to show.
    if cx.try_global::<test_runner::Running>().is_some_and(|r| r.0) {
        return;
    }
    let reveal = matches!(
        R::try_from(pause.reason),
        Ok(R::Breakpoint | R::Watchpoint | R::Exception | R::RunTo)
    );
    if !reveal || !configuration::get_bool(cx, "debug.focusEditorOnBreak") {
        return;
    }
    cx.defer(|cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, cx| {
                commands::execute("console.openDisassembly", window, cx)
            });
        }
    });
}

pub use cds_language::fence_tokens;
pub use launch::{LaunchConfig, Resolve, emulator_mcp_servers, resolve_from_settings};

/// Opens Disassembly on a CPU at an address (the chat's ui_open).
pub fn show_disassembly(cpu: &str, address: u64, window: &mut Window, cx: &mut App) {
    disassembly::show(cpu, address, window, cx)
}

/// Opens Memory in a space at an address (the chat's ui_open).
pub fn show_memory(space: String, address: u64, window: &mut Window, cx: &mut App) {
    memory::show(space, address, window, cx)
}

/// The CPU the chat's tools use when they name none: the connected console's first CPU (the EE on a PS2, the
/// ARM9 on a DS). None while nothing is connected.
pub fn default_cpu(cx: &App) -> Option<String> {
    default_cpu_of(target::description(cx)?)
}

fn default_cpu_of(d: &pb::TargetDescription) -> Option<String> {
    d.cpus.first().map(|c| c.id.clone())
}

/// The memory space the chat's tools use when they name none: the first CPU's code space, else the first space.
pub fn default_space(cx: &App) -> Option<String> {
    default_space_of(target::description(cx)?)
}

fn default_space_of(d: &pb::TargetDescription) -> Option<String> {
    d.cpus
        .first()
        .map(|c| c.code_space.clone())
        .filter(|s| !s.is_empty())
        .or_else(|| d.spaces.first().map(|s| s.id.clone()))
}

pub fn refresh_description(cx: &mut App) {
    target::refresh_description(cx)
}

/// The emulator's state in a line or two (the chat's ui_state).
pub fn summary(cx: &App) -> String {
    let Some(c) = target::console(cx) else {
        return "emulator: none started".into();
    };
    let mut line = format!("emulator: {:?}", c.state).to_lowercase();
    if let Some(d) = &c.description {
        let system = d
            .system
            .as_ref()
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let game = d
            .game
            .as_ref()
            .map(|g| {
                if g.title.is_empty() {
                    g.serial.clone()
                } else {
                    g.title.clone()
                }
            })
            .unwrap_or_default();
        line.push_str(&format!(
            " · {system}{}",
            if game.is_empty() {
                String::new()
            } else {
                format!(" · {game}")
            }
        ));
    }
    if let Some(address) = &c.address {
        line.push_str(&format!(" at {address}"));
    }
    match &c.paused {
        Some(p) => line.push_str(&format!(
            "\npaused: {} at {:08X} ({:?})",
            p.cpu,
            p.pcs.get(&p.cpu).copied().unwrap_or(0),
            pb::PauseReason::try_from(p.reason).unwrap_or(pb::PauseReason::Unspecified)
        )),
        None if c.state == target::State::Connected => line.push_str("\nrunning"),
        None => {}
    }
    line
}

/// What the emulator is playing, for Discord's presence (`contrib/presence`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NowPlaying {
    /// The console's id ("ps2") and name ("PlayStation 2").
    pub console_id: String,
    pub console: String,
    /// The emulator's own name ("Ps2Emulator"), when it gave one.
    pub emulator: Option<String>,
    /// The game: its title, else its title in the pack's game list, else its serial.
    pub game: Option<String>,
    /// A public https link to the game's box cover (the pack's cover source).
    pub cover: Option<String>,
}

/// What the connected emulator plays; None while none is connected (or only memory dumps are open).
pub fn now_playing(cx: &App) -> Option<NowPlaying> {
    let c = target::console(cx)?;
    if c.state != State::Connected {
        return None;
    }
    let d = c.description.as_ref()?;
    let system = d.system.as_ref()?;
    if system.id.is_empty() || system.id == "dumps" {
        return None;
    }
    let console = crate::contrib::packs::for_console(&system.id)
        .and_then(|p| p.manifest["console"]["name"].as_str().map(str::to_owned))
        .unwrap_or_else(|| system.name.clone());
    let serial = d
        .game
        .as_ref()
        .map(|g| g.serial.trim().to_owned())
        .unwrap_or_default();
    let game = d
        .game
        .as_ref()
        .map(|g| g.title.trim().to_owned())
        .filter(|t| !t.is_empty())
        .or_else(|| game_art::known_game(&system.id, &serial).map(|g| g.title.clone()))
        .or_else(|| (!serial.is_empty()).then(|| serial.clone()));
    Some(NowPlaying {
        console_id: system.id.clone(),
        console,
        emulator: c
            .hello
            .as_ref()
            .map(|h| h.emulator_name.trim().to_owned())
            .filter(|n| !n.is_empty()),
        game,
        cover: game_art::public_cover(&system.id, &serial),
    })
}

/// Shows the game once an emulator connects, as the web build does.
pub fn open_game_on_connect(cx: &mut App) {
    cx.defer(|cx| {
        if let Some(window) = cx.active_window() {
            let _ = window.update(cx, |_, window, cx| {
                open_editor(game::GAME_VIEW, "Game", icons::DEVICE_DESKTOP, window, cx)
            });
        }
    });
}

fn open_editor(
    type_id: &'static str,
    title: &'static str,
    glyph: Glyph,
    window: &mut Window,
    cx: &mut App,
) {
    let input = contributions::EditorInput {
        type_id,
        resource: type_id.into(),
        title: title.into(),
        icon: glyph,
        description: None,
    };
    crate::workbench::editors::open_editor(input, true, window, cx);
}

/// View › Emulator, which lists every page of the emulator.
pub const EMULATOR_MENU: &str = "emulator";

pub fn activate(cx: &mut App) {
    // View › Emulator: every page of the emulator, for those who do not use the command palette. Other features
    // (online, debug commands, packs) put theirs in it too.
    menus::register_submenu(cx, "view", "1_open", 2., EMULATOR_MENU, "Emulator");
    for (group, order, command, title) in [
        ("1_game", 1., "console.openGame", "Game"),
        ("1_game", 2., "console.controller", "Controller"),
        ("1_game", 3., "console.setup", "Console Setup"),
        ("1_game", 4., "console.showOutput", "Emulator Output"),
        ("2_debug", 1., "console.openDisassembly", "Disassembly"),
        ("2_debug", 2., "console.openMemory", "Memory"),
        ("2_debug", 3., "console.openMemoryDump", "Open Memory Dump…"),
        ("2_debug", 4., "console.openLabelManager", "Label Manager"),
        ("2_debug", 5., "console.accessTrace", "Access Trace"),
        ("2_debug", 5.5, "console.codeCoverage", "Code Coverage"),
        ("2_debug", 6., "console.memoryDiff", "Memory Diff"),
        ("2_debug", 7., "console.snapshotManager", "Snapshot Manager"),
        ("2_debug", 8., "console.structFinder", "Struct Finder"),
        (
            "2_debug",
            9.,
            "console.functionSignatures",
            "Function Signatures",
        ),
        ("3_cheats", 1., "console.cheatManager", "Cheat Manager"),
        ("3_cheats", 2., "console.scanner", "Cheat Scanner"),
        ("3_cheats", 3., "console.cheatArchive", "Cheat Archive"),
        ("3_cheats", 4., "cheats.convert", "Code Converter"),
        ("3_cheats", 5., "console.codePorter", "Code Porter"),
        ("3_cheats", 6., "console.codeHunter", "Code Hunter"),
        ("3_cheats", 7., "console.hookWizard", "Hook Wizard"),
        ("3_cheats", 8., "console.modMenuBuilder", "Mod-Menu Builder"),
        ("3_cheats", 9., "console.testRun", "Code Test Run"),
        ("5_more", 2., "console.compatibility", "Game Compatibility"),
    ] {
        menus::register(
            cx,
            MenuEntry::new("view", group, order, command)
                .title(title)
                .in_submenu(EMULATOR_MENU),
        );
    }

    register_settings(cx);
    ai_labels::register(cx);
    ai_cheats::register(cx);
    ai_code::register(cx);
    ai_progress::register(cx);
    ai_studio::register(cx);
    data_formats::register(cx);
    bridge::register(cx);
    sound::register(cx);
    load_game::register(cx);
    contributions::register_editor_type(cx, disassembly::DISASSEMBLY, |_, window, cx| {
        let view = cx.new(|cx| disassembly::Disassembly::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, game::GAME_VIEW, |_, _, cx| {
        let view = cx.new(game::GameView::new);
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, label_manager::LABEL_MANAGER, |_, window, cx| {
        let view = cx.new(|cx| label_manager::LabelManager::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, setup::SETUP, |_, _, cx| {
        let view = cx.new(setup::Setup::new);
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_floating(cx, debug_toolbar::render_floating);
    contributions::register_editor_bar(cx, debug_toolbar::render_docked);
    cds_language::activate(cx);
    contributions::register_editor_type(cx, snapshot_views::SNAPSHOT_MANAGER, |_, window, cx| {
        let view = cx.new(|cx| snapshot_views::SnapshotManager::new(window, cx));
        contributions::EditorInstance::new(view)
    });
    contributions::register_editor_type(cx, cheat_archive::CHEAT_ARCHIVE, |_, window, cx| {
        let view = cx.new(|cx| cheat_archive::CheatArchive::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, compatibility::COMPATIBILITY, |_, window, cx| {
        let view = cx.new(|cx| compatibility::Compatibility::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, hook_wizard::HOOK_WIZARD, |_, window, cx| {
        let view = cx.new(|cx| hook_wizard::HookWizard::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, mod_menu_builder::MOD_MENU_BUILDER, |_, window, cx| {
        let view = cx.new(|cx| mod_menu_builder::ModMenuBuilder::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, code_hunter::CODE_HUNTER, |_, window, cx| {
        let view = cx.new(|cx| code_hunter::CodeHunter::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, signature_view::SIGNATURES, |_, window, cx| {
        let view = cx.new(|cx| signature_view::SignatureView::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, struct_finder::STRUCT_FINDER, |_, window, cx| {
        let view = cx.new(|cx| struct_finder::StructFinder::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, test_runner::TEST_RUNNER, |_, window, cx| {
        let view = cx.new(|cx| test_runner::TestRunner::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, code_porter::CODE_PORTER, |_, window, cx| {
        let view = cx.new(|cx| code_porter::CodePorter::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, memory_diff::MEMORY_DIFF, |_, window, cx| {
        let view = cx.new(|cx| memory_diff::MemoryDiff::new(window, cx));
        contributions::EditorInstance::new(view)
    });
    contributions::register_editor_type(cx, access_trace::ACCESS_TRACE, |_, _, cx| {
        let view = cx.new(access_trace::AccessTrace::new);
        contributions::EditorInstance::new(view)
    });
    contributions::register_editor_type(cx, coverage::COVERAGE, |_, window, cx| {
        let view = cx.new(|cx| coverage::CoveragePage::new(window, cx));
        contributions::EditorInstance::new(view)
    });
    contributions::register_editor_type(cx, scanner::SCANNER, |_, window, cx| {
        let view = cx.new(|cx| scanner::Scanner::new(window, cx));
        contributions::EditorInstance::new(view)
    });
    cheat_formats::activate(cx);
    contributions::register_editor_type(cx, cheat_converter::CONVERTER, |_, window, cx| {
        let view = cx.new(|cx| cheat_converter::CheatConverter::new(window, cx));
        contributions::EditorInstance::new(view)
    });
    contributions::register_editor_type(cx, cheat_manager::CHEAT_MANAGER, |_, window, cx| {
        let view = cx.new(|cx| cheat_manager::CheatManager::new(window, cx));
        contributions::EditorInstance::new(view)
    });
    contributions::register_view(
        cx,
        View::new("console.cheats", "run", "Cheats", cheats_view::render)
            .order(5)
            .action("console.scanner", icons::SEARCH, "Cheat Scanner")
            .action("console.cheatManager", icons::SPARKLE, "Cheat Manager")
            .action("cheats.convert", icons::ARROW_SWAP, "Code Converter")
            .action("console.codePorter", icons::REPO_FORKED, "Code Porter")
            .action("console.cheatArchive", icons::LIBRARY, "Cheat Archive"),
    );
    contributions::register_editor_type(cx, controller::CONTROLLER, |_, window, cx| {
        let view = cx.new(|cx| controller::Controller::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_editor_type(cx, memory::MEMORY, |_, window, cx| {
        let view = cx.new(|cx| memory::MemoryEditor::new(window, cx));
        let mut instance = contributions::EditorInstance::new(view.clone());
        instance.focus = Some(Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_view_container(
        cx,
        ViewContainer {
            id: "run",
            title: "Run and Debug",
            icon: icons::DEBUG_ALT,
            location: Location::Sidebar,
            order: 3,
        },
    );
    contributions::register_view(
        cx,
        View::new("console.target", "run", "Emulator", render_target)
            .order(0)
            .fit()
            .dynamic_name(|cx| {
                target::console(cx)
                    .and_then(|c| {
                        c.description
                            .as_ref()?
                            .system
                            .as_ref()
                            .map(|s| SharedString::from(s.name.clone()))
                    })
                    .unwrap_or_else(|| "Emulator".into())
            })
            .action("console.start", icons::DEBUG_START, "Start Emulator…")
            .action("console.openGame", icons::DEVICE_DESKTOP, "Game")
            .action("console.setup", icons::SETTINGS_GEAR, "Console Setup")
            .action(
                "console.compatibility",
                icons::CHECKLIST,
                "Game Compatibility",
            )
            .action("console.cheatArchive", icons::LIBRARY, "Cheat Archive")
            .action(
                "debugCommands.show",
                icons::DEBUG_CONSOLE,
                "Debug Commands (Bots and Scripts)",
            ),
    );
    contributions::register_view(
        cx,
        View::new("console.registers", "run", "Registers", render_registers).order(1),
    );
    contributions::register_view(
        cx,
        View::new(
            "console.breakpoints",
            "run",
            "Breakpoints",
            render_breakpoints,
        )
        .order(2)
        .action("console.addBreakpoint", icons::ADD, "Add Breakpoint…")
        .action(
            "console.removeAllBreakpoints",
            icons::CLOSE_ALL,
            "Remove All Breakpoints",
        ),
    );
    map_views::activate(cx);

    let connected = |cx: &App| target::is_connected(cx);
    let paused = |cx: &App| target::is_paused(cx);
    let running = |cx: &App| target::is_connected(cx) && !target::is_paused(cx);
    let list: Vec<(Command, &[&str], Option<MenuEntry>)> = vec![
        (
            Command::new(
                "console.startConfiguration",
                "Start Emulator…",
                |window, cx| {
                    show_run(cx);
                    start_configuration(window, cx);
                },
            )
            .category("Run"),
            &[],
            Some(
                MenuEntry::new("run", "1_debug", 1., "console.startConfiguration")
                    .title("Start Emulator…"),
            ),
        ),
        (
            Command::with_arg(
                "console.startConfigurationAt",
                "Start Launch Configuration",
                |arg, window, cx| {
                    let configs = launch::configurations(cx);
                    if let Some(c) = arg
                        .and_then(|a| a.parse::<usize>().ok())
                        .and_then(|i| configs.get(i).cloned())
                    {
                        launch::start(c, window, cx);
                    }
                },
            )
            .hidden(),
            &[],
            None,
        ),
        (
            Command::with_arg(
                "console.attach",
                "Attach to Emulator…",
                |arg, window, cx| {
                    show_run(cx);
                    // An address given (a caller that knows it) attaches at once; else ask, defaulting to the setting.
                    if let Some(address) = arg {
                        target::attach(address.to_string(), cx);
                        return;
                    }
                    let default = configuration::get_string(cx, "ps2Emulator.debugServer");
                    quick_input::prompt(
                        format!("host:port (Enter for {default})"),
                        move |text, _, cx| {
                            let address = if text.trim().is_empty() {
                                default.to_string()
                            } else {
                                text.trim().to_owned()
                            };
                            target::attach(address, cx);
                        },
                        window,
                        cx,
                    );
                },
            )
            .category("Run"),
            &[],
            Some(
                MenuEntry::new("run", "1_debug", 2., "console.attach").title("Attach to Emulator…"),
            ),
        ),
        (
            Command::new(
                "console.startOrContinue",
                "Start or Continue",
                |window, cx| {
                    if target::is_paused(cx) {
                        target::resume(cx);
                    } else if !target::is_connected(cx) {
                        commands::execute("console.start", window, cx);
                    }
                },
            )
            .category("Run")
            .hidden(),
            &["f5"],
            None,
        ),
        (
            Command::new("console.stop", "Stop", |_, cx| target::shutdown(cx))
                .category("Run")
                .enabled(|cx| target::console(cx).is_some_and(target::Console::can_stop)),
            &["shift+f5"],
            Some(MenuEntry::new("run", "1_debug", 3., "console.stop").title("Stop")),
        ),
        (
            Command::new("console.pause", "Pause", |_, cx| target::pause(cx))
                .category("Run")
                .enabled(running),
            &["f6"],
            Some(MenuEntry::new("run", "2_execution", 1., "console.pause")),
        ),
        (
            Command::new("console.resume", "Continue", |_, cx| target::resume(cx))
                .category("Run")
                .enabled(paused),
            &[],
            Some(MenuEntry::new("run", "2_execution", 2., "console.resume")),
        ),
        (
            Command::new("console.stepOver", "Step Over", |_, cx| {
                target::step(pb::StepKind::Over, cx)
            })
            .category("Run")
            .enabled(paused),
            &["f10"],
            Some(MenuEntry::new("run", "2_execution", 3., "console.stepOver")),
        ),
        (
            Command::new("console.stepInto", "Step Into", |_, cx| {
                target::step(pb::StepKind::Into, cx)
            })
            .category("Run")
            .enabled(paused),
            &["f11"],
            Some(MenuEntry::new("run", "2_execution", 4., "console.stepInto")),
        ),
        (
            Command::new("console.stepOut", "Step Out", |_, cx| {
                target::step(pb::StepKind::Out, cx)
            })
            .category("Run")
            .enabled(paused),
            &["shift+f11"],
            Some(MenuEntry::new("run", "2_execution", 5., "console.stepOut")),
        ),
        (
            Command::new("console.reset", "Reset the Console", |_, cx| {
                target::reset(cx)
            })
            .category("Run")
            .enabled(connected),
            &[],
            Some(MenuEntry::new("run", "2_execution", 9., "console.reset").title("Reset")),
        ),
        (
            Command::new(
                "console.removeAllBreakpoints",
                "Remove All Breakpoints",
                |_, cx| {
                    let ids: Vec<u64> = target::console(cx)
                        .map(|c| c.breakpoints.iter().map(|b| b.id).collect())
                        .unwrap_or_default();
                    for id in ids {
                        target::remove_breakpoint(id, cx);
                    }
                },
            )
            .category("Run")
            .enabled(|cx| target::console(cx).is_some_and(|c| !c.breakpoints.is_empty())),
            &[],
            Some(MenuEntry::new(
                "run",
                "3_breakpoints",
                9.,
                "console.removeAllBreakpoints",
            )),
        ),
        (
            Command::new("console.refreshModules", "Refresh Modules", |_, cx| {
                target::refresh_modules(cx)
            })
            .category("Run")
            .enabled(connected),
            &[],
            None,
        ),
        (
            Command::new("console.refreshSymbols", "Refresh Symbols", |_, cx| {
                labels::refresh_symbols(cx)
            })
            .category("Run")
            .enabled(connected),
            &[],
            None,
        ),
        (
            Command::with_arg(
                "console.addBreakpoint",
                "Add Breakpoint…",
                |arg, window, cx| {
                    let Some(cpu) = target::step_cpu(cx) else {
                        return;
                    };
                    // An address given (hex) sets it at once; else ask.
                    if let Some(address) = arg.as_deref().and_then(disassembly::parse_address) {
                        target::add_breakpoint(cpu, address, cx);
                        return;
                    }
                    quick_input::prompt(
                        format!("Address of an execute breakpoint on {cpu} (hex)"),
                        move |text, _, cx| {
                            let text = text
                                .trim()
                                .trim_start_matches("0x")
                                .trim_start_matches("0X");
                            match u64::from_str_radix(text, 16) {
                                Ok(address) => target::add_breakpoint(cpu.clone(), address, cx),
                                Err(_) => crate::platform::output::log(
                                    cx,
                                    format!("[warning] '{text}' is not a hex address"),
                                ),
                            }
                        },
                        window,
                        cx,
                    );
                },
            )
            .category("Run")
            .enabled(connected),
            &[],
            Some(
                MenuEntry::new("run", "3_breakpoints", 1., "console.addBreakpoint")
                    .title("New Breakpoint…"),
            ),
        ),
        (
            Command::new("console.openLabelManager", "Label Manager", |window, cx| {
                open_editor(
                    label_manager::LABEL_MANAGER,
                    "Label Manager",
                    icons::TAG,
                    window,
                    cx,
                )
            })
            .category("Run"),
            &[],
            None,
        ),
        (
            Command::with_arg(
                "console.setup",
                "Console Setup (Controllers, Memory Cards, Accessories)",
                |arg, window, cx| {
                    if let Some(tab) = arg.and_then(|a| setup::Tab::parse(&a)) {
                        setup::request_tab(cx, tab);
                    }
                    open_editor(
                        setup::SETUP,
                        "Console Setup",
                        icons::SETTINGS_GEAR,
                        window,
                        cx,
                    )
                },
            )
            .category("Run"),
            &[],
            None,
        ),
        (
            Command::new(
                "console.snapshotManager",
                "Snapshot Manager",
                |window, cx| {
                    open_editor(
                        snapshot_views::SNAPSHOT_MANAGER,
                        "Snapshot Manager",
                        icons::DEVICE_CAMERA,
                        window,
                        cx,
                    )
                },
            )
            .category("Run"),
            &[],
            None,
        ),
        (
            Command::new("console.memoryDiff", "Memory Diff", |window, cx| {
                open_editor(
                    memory_diff::MEMORY_DIFF,
                    "Memory Diff",
                    icons::DIFF,
                    window,
                    cx,
                )
            })
            .category("Run"),
            &[],
            None,
        ),
        (
            Command::new("console.accessTrace", "Access Trace", |window, cx| {
                open_editor(
                    access_trace::ACCESS_TRACE,
                    "Access Trace",
                    icons::PULSE,
                    window,
                    cx,
                )
            })
            .category("Run"),
            &[],
            None,
        ),
        (
            Command::new("console.codeCoverage", "Code Coverage", |window, cx| {
                open_editor(
                    coverage::COVERAGE,
                    "Code Coverage",
                    icons::COVERAGE,
                    window,
                    cx,
                )
            })
            .category("Run"),
            &[],
            None,
        ),
        (
            // For a key of one's own: the game has the focus when the moment comes.
            Command::new(
                "console.markCoverage",
                "Code Coverage: Mark This Moment",
                |_, cx| coverage::mark(cx),
            )
            .category("Run")
            .enabled(coverage::is_recording),
            &[],
            None,
        ),
        (
            Command::new("console.scanner", "Cheat Scanner", |window, cx| {
                open_editor(scanner::SCANNER, "Cheat Scanner", icons::SEARCH, window, cx)
            })
            .category("Run"),
            &[],
            None,
        ),
        (
            Command::new("console.cheatManager", "Cheat Manager", |window, cx| {
                open_editor(
                    cheat_manager::CHEAT_MANAGER,
                    "Cheat Manager",
                    icons::SPARKLE,
                    window,
                    cx,
                )
            })
            .category("Run"),
            &[],
            None,
        ),
        (
            Command::new(
                "cheats.convert",
                "Code Converter (Convert Cheat Codes)",
                |window, cx| {
                    let input = contributions::EditorInput {
                        type_id: cheat_converter::CONVERTER,
                        resource: "cheats-converter".into(),
                        title: "Code Converter".into(),
                        icon: icons::ARROW_SWAP,
                        description: None,
                    };
                    crate::workbench::editors::open_editor(input, true, window, cx);
                },
            )
            .category("Cheats"),
            &[],
            None,
        ),
        (
            Command::new("console.controller", "Controller", |window, cx| {
                open_editor(
                    controller::CONTROLLER,
                    "Controller",
                    icons::GAME,
                    window,
                    cx,
                )
            })
            .category("Run"),
            &[],
            None,
        ),
        (
            Command::new("console.openGame", "Show Game", |window, cx| {
                open_editor(game::GAME_VIEW, "Game", icons::DEVICE_DESKTOP, window, cx)
            })
            .category("Run")
            .enabled(connected),
            &[],
            None,
        ),
        (
            Command::new("console.openDisassembly", "Disassembly", |window, cx| {
                open_editor(
                    disassembly::DISASSEMBLY,
                    "Disassembly",
                    icons::SYMBOL_MISC,
                    window,
                    cx,
                )
            })
            .category("Run")
            .enabled(|cx| target::is_connected(cx) || memory_dump::any(cx)),
            &[],
            Some(MenuEntry::new(
                "run",
                "4_views",
                1.,
                "console.openDisassembly",
            )),
        ),
        (
            Command::new("console.openMemory", "Memory", |window, cx| {
                open_editor(memory::MEMORY, "Memory", icons::DATABASE, window, cx)
            })
            .category("Run")
            .enabled(|cx| target::is_connected(cx) || memory_dump::any(cx)),
            &[],
            Some(MenuEntry::new("run", "4_views", 2., "console.openMemory")),
        ),
        (
            Command::new("console.start", "Start Emulator…", |window, cx| {
                show_run(cx);
                // The open console workspace if there is one, else a launch configuration.
                match workspace::active(cx) {
                    Some((path, _)) => workspace::start(&path, window, cx),
                    None => start_configuration(window, cx),
                }
            })
            .category("Run")
            .hidden(),
            &[],
            None,
        ),
        (
            Command::new(
                "console.newWorkspace",
                "New Console Workspace…",
                workspace::create,
            )
            .category("Console"),
            &[],
            Some(MenuEntry::new("file", "1_new", 5., "console.newWorkspace")),
        ),
        (
            Command::with_arg(
                "console.newWorkspaceFor",
                "New Console Workspace for",
                |arg, window, cx| {
                    if let Some(pack) = arg {
                        workspace::create_for(pack.to_string(), window, cx)
                    }
                },
            )
            .hidden(),
            &[],
            None,
        ),
        (
            Command::with_arg(
                "console.openWorkspace",
                "Open Console Workspace…",
                |arg, window, cx| match arg {
                    Some(path) => workspace::open(std::path::Path::new(path.as_ref()), window, cx),
                    None => workspace::open_dialog(window, cx),
                },
            )
            .category("Console"),
            &[],
            Some(MenuEntry::new(
                "file",
                "2_open",
                5.,
                "console.openWorkspace",
            )),
        ),
        (
            Command::new(
                "console.openActiveWorkspace",
                "Open the Active Console Workspace",
                |window, cx| {
                    if let Some((path, _)) = workspace::active(cx) {
                        workspace::open(&path, window, cx)
                    }
                },
            )
            .category("Console")
            .enabled(|cx| workspace::active(cx).is_some()),
            &[],
            None,
        ),
        (
            Command::new(
                "console.saveWorkspaceSetup",
                "Save Current Setup to the Console Workspace",
                |_, cx| workspace::save_setup(cx),
            )
            .category("Console")
            .enabled(|cx| workspace::active(cx).is_some() && target::is_connected(cx)),
            &[],
            None,
        ),
        (
            Command::new(
                "console.registerFileTypes",
                "Register Console Workspace File Types with Windows",
                |_, cx| workspace::register_file_types(cx),
            )
            .category("Console"),
            &[],
            None,
        ),
        (
            Command::with_arg(
                "console.openMemoryDump",
                "Open Memory Dump…",
                |arg, window, cx| match arg {
                    Some(path) => open_dump(std::path::PathBuf::from(path.to_string()), window, cx),
                    None => {
                        let answer = crate::platform::dialogs::prompt_for_paths(
                            cx,
                            gpui_kit::PathPromptOptions {
                                files: true,
                                directories: false,
                                multiple: false,
                                prompt: Some("Open a memory dump (EE RAM is 32 MB from 0)".into()),
                            },
                        );
                        let handle = window.window_handle();
                        cx.spawn(async move |cx| {
                            if let Ok(Ok(Some(paths))) = answer.await
                                && let Some(path) = paths.into_iter().next()
                            {
                                let _ =
                                    handle.update(cx, |_, window, cx| open_dump(path, window, cx));
                            }
                        })
                        .detach();
                    }
                },
            )
            .category("Run"),
            &[],
            Some(MenuEntry::new(
                "run",
                "4_views",
                4.,
                "console.openMemoryDump",
            )),
        ),
        (
            Command::new(
                "console.closeMemoryDump",
                "Close Memory Dump…",
                |window, cx| {
                    let items = memory_dump::list(cx)
                        .into_iter()
                        .map(|d| quick_input::QuickPickItem {
                            label: d.path.clone().into(),
                            keys: None,
                            keywords: vec![],
                            run: commands::RunCommand::with_arg("console.closeMemoryDumpId", d.id),
                        })
                        .collect();
                    quick_input::show("Close which memory dump?", items, window, cx);
                },
            )
            .category("Run")
            .enabled(memory_dump::any),
            &[],
            None,
        ),
        (
            Command::with_arg(
                "console.closeMemoryDumpId",
                "Close Memory Dump",
                |arg, _, cx| {
                    if let Some(id) = arg {
                        memory_dump::close(&id, cx)
                    }
                },
            )
            .hidden(),
            &[],
            None,
        ),
        (
            Command::with_arg(
                "console.cheatArchive",
                "Cheat Archive",
                |arg, window, cx| cheat_archive::show(arg.map(|a| a.to_string()), window, cx),
            )
            .category("Cheats"),
            &[],
            None,
        ),
        (
            Command::new(
                "console.compatibility",
                "Game Compatibility",
                compatibility::show,
            )
            .category("Console"),
            &[],
            None,
        ),
        (
            Command::new("console.codePorter", "Code Porter", code_porter::show).category("Cheats"),
            &[],
            None,
        ),
        (
            Command::new("console.hookWizard", "Hook Wizard", |window, cx| {
                hook_wizard::show(None, window, cx)
            })
            .category("Cheats"),
            &[],
            None,
        ),
        (
            Command::new("console.testRun", "Code Test Run", |window, cx| {
                test_runner::show(window, cx)
            })
            .category("Cheats"),
            &[],
            None,
        ),
        (
            Command::new("console.structFinder", "Struct Finder", |window, cx| {
                struct_finder::show(window, cx)
            })
            .category("Cheats"),
            &[],
            None,
        ),
        (
            Command::new(
                "console.functionSignatures",
                "Function Signatures",
                signature_view::show,
            )
            .category("Cheats"),
            &[],
            None,
        ),
        (
            Command::new("console.codeHunter", "Code Hunter", code_hunter::show).category("Cheats"),
            &[],
            None,
        ),
        (
            Command::new(
                "console.modMenuBuilder",
                "Mod-Menu Builder",
                mod_menu_builder::show,
            )
            .category("Cheats"),
            &[],
            None,
        ),
        (
            Command::new("console.showOutput", "Show Emulator Output", |_, cx| {
                crate::base::storage::set("output.channel", target::OUTPUT_CHANNEL);
                workbench::update(cx, |wb, cx| wb.show_panel_container("output", cx));
                crate::contrib::output::scroll_to_end(cx);
            })
            .category("Run"),
            &[],
            None,
        ),
    ];
    for (command, keys, menu) in list {
        let id = command.id.clone();
        commands::register(cx, command);
        // GPUI shows the last binding of an action, so the main key (listed first) is bound last.
        for key in keys.iter().rev() {
            keybindings::register(cx, key, &id);
        }
        if let Some(menu) = menu {
            menus::register(cx, menu);
        }
    }
    keybindings::register(cx, "ctrl+shift+d", "workbench.view.run");

    // The status bar's left: the emulator and whether it runs, as the web build's.
    contributions::register_status_item(
        cx,
        StatusItem {
            id: "status.console",
            alignment: Alignment::Left,
            priority: 100,
            text: Rc::new(|cx| {
                let c = target::console(cx)?;
                let name = c
                    .hello
                    .as_ref()
                    .map(|h| h.emulator_name.clone())
                    .unwrap_or_else(|| c.name.clone());
                match c.state {
                    State::Connected => Some(
                        format!(
                            "{name}: {}",
                            if c.paused.is_some() {
                                "Paused"
                            } else {
                                "Running"
                            }
                        )
                        .into(),
                    ),
                    State::Launching => Some(format!("Starting {name}…").into()),
                    _ => None,
                }
            }),
            command: Some("workbench.view.run"),
            tooltip: Some("Run and Debug"),
        },
    );

    memory_dump::restore(cx);
    // The console workspace F5 starts, as the web build's.
    workspace::restore(cx);
    contributions::register_status_item(
        cx,
        StatusItem {
            id: "console.workspace",
            alignment: Alignment::Left,
            priority: 79,
            text: Rc::new(|cx| workspace::active(cx).map(|(_, w)| w.name().into())),
            command: Some("console.openActiveWorkspace"),
            tooltip: Some("Console workspace: F5 starts it"),
        },
    );
    contributions::register_editor_type(
        cx,
        workspace_editor::WORKSPACE_EDITOR,
        |input, window, cx| {
            let path = std::path::PathBuf::from(input.resource.to_string());
            let view = cx.new(|cx| workspace_editor::WorkspaceEditor::new(path, window, cx));
            let mut instance = contributions::EditorInstance::new(view.clone());
            instance.focus = Some(Rc::new(move |window, cx| {
                view.read(cx).focus_handle(cx).focus(window, cx)
            }));
            instance
        },
    );
    contributions::register_file_editor(cx, |path, _| {
        workspace::workspace_console(path).map(|_| workspace_editor::input(path))
    });

    // Stop a launched emulator when Studio closes, once it saved its memory cards.
    crate::platform::closing::before_close(cx, target::before_close);
    cx.on_app_quit(|cx| {
        target::stop(cx);
        async {}
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_default_to_the_connected_consoles_first_cpu() {
        let cpu = |id: &str, code_space: &str| pb::Cpu {
            id: id.into(),
            code_space: code_space.into(),
            ..Default::default()
        };
        let space = |id: &str| pb::MemorySpace {
            id: id.into(),
            ..Default::default()
        };
        let nds = pb::TargetDescription {
            cpus: vec![cpu("arm9", "arm9"), cpu("arm7", "arm7")],
            spaces: vec![space("arm9"), space("arm7"), space("main-ram")],
            ..Default::default()
        };
        assert_eq!(default_cpu_of(&nds).as_deref(), Some("arm9"));
        assert_eq!(default_space_of(&nds).as_deref(), Some("arm9"));
        let ps2 = pb::TargetDescription {
            cpus: vec![cpu("ee", "ee"), cpu("iop", "iop")],
            spaces: vec![space("ee-ram"), space("ee")],
            ..Default::default()
        };
        assert_eq!(default_cpu_of(&ps2).as_deref(), Some("ee"));
        assert_eq!(default_space_of(&ps2).as_deref(), Some("ee"));
        let no_code = pb::TargetDescription {
            cpus: vec![cpu("cpu", "")],
            spaces: vec![space("bus")],
            ..Default::default()
        };
        assert_eq!(default_space_of(&no_code).as_deref(), Some("bus"));
        assert_eq!(default_cpu_of(&pb::TargetDescription::default()), None);
    }

    #[test]
    fn shows_register_values_as_hex_of_their_width() {
        let v = pb::Value {
            bytes: vec![0x78, 0x56, 0x34, 0x12],
            u64: None,
        };
        assert_eq!(value_hex(&v, 32), "12345678");
        assert_eq!(value_hex(&v, 16), "5678");
        assert_eq!(
            value_hex(
                &pb::Value {
                    bytes: vec![1],
                    u64: None
                },
                64
            ),
            "0000000000000001"
        );
        let n = pb::Value {
            bytes: vec![],
            u64: Some(0xbfc0_0000),
        };
        assert_eq!(value_hex(&n, 32), "bfc00000");
    }
}
