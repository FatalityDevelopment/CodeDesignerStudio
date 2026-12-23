//! Tools: every tool Studio has on one page, by what it is for, with a line on each. Names, keys and whether a tool can
//! open now are read from the menus, the keybindings and the commands, so they are kept once; only the line, the icon
//! and the group are here. A page a feature puts in View › Emulator without a line here is still listed, last.

use gpui_kit::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    component::Sizable,
    component::input::{Input, InputEvent, InputState},
    component::tooltip::Tooltip,
    div,
    prelude::FluentBuilder,
    px, rgb,
};

use super::target;
use crate::{
    base::icons::{self, Glyph, icon},
    platform::{commands, keybindings, menus},
    theme,
    workbench::{
        page::{self, muted, section_title},
        parts,
    },
};

pub const TOOLS: &str = "console.tools";

/// What is said of a tool beside what its command and menu entry say.
struct About {
    command: &'static str,
    /// What the command is given: the page's tab.
    arg: Option<&'static str>,
    /// A name for the tool when it is only a part of what the command opens.
    name: Option<&'static str>,
    icon: Glyph,
    line: &'static str,
    /// It does nothing without an emulator.
    live: bool,
}

const fn about(command: &'static str, icon: Glyph, line: &'static str) -> About {
    About {
        command,
        arg: None,
        name: None,
        icon,
        line,
        live: false,
    }
}

impl About {
    const fn live(mut self) -> Self {
        self.live = true;
        self
    }

    const fn part(mut self, arg: &'static str, name: &'static str) -> Self {
        self.arg = Some(arg);
        self.name = Some(name);
        self
    }
}

const GROUPS: &[(&str, &[About])] = &[
    (
        "Cheats",
        &[
            about(
                "console.cheatManager",
                icons::SPARKLE,
                "Your cheats for a game: tick, edit, sort and send them.",
            ),
            about(
                "console.scanner",
                icons::SEARCH,
                "Finds where the game keeps a value, by watching it change.",
            )
            .live(),
            about(
                "console.cheatArchive",
                icons::LIBRARY,
                "Looks through folders of ready-made cheat files.",
            ),
            about(
                "cheats.convert",
                icons::ARROW_SWAP,
                "Turns one cheat device's codes into another's.",
            ),
            about(
                "console.codePorter",
                icons::REPO_FORKED,
                "Moves codes to another version of the same game.",
            ),
            about(
                "console.modMenuBuilder",
                icons::CHECKLIST,
                "Puts cheats on controller buttons, in one cheat.",
            ),
            about(
                "console.codeHunter",
                icons::TARGET,
                "Claude finds a value in the game and makes a cheat of it.",
            )
            .live(),
        ],
    ),
    (
        "Memory",
        &[
            about(
                "console.openMemory",
                icons::DATABASE,
                "Shows and changes memory as hex and text.",
            )
            .live(),
            about(
                "console.memoryDiff",
                icons::DIFF,
                "Shows what differs between two moments.",
            ),
            about(
                "console.accessTrace",
                icons::PULSE,
                "Lists the code that reads or writes an address.",
            )
            .live(),
            about(
                "console.structFinder",
                icons::LIST_TREE,
                "Works out an object's fields from the code that uses it.",
            )
            .live(),
            about(
                "console.openMemoryDump",
                icons::FILE_BINARY,
                "Opens a memory dump file as if it were a console.",
            ),
        ],
    ),
    (
        "Code",
        &[
            about(
                "console.openDisassembly",
                icons::SYMBOL_MISC,
                "Shows the game's code; set breakpoints and step.",
            )
            .live(),
            about(
                "console.hookWizard",
                icons::DEBUG_STEP_INTO,
                "Makes the game run your code from a place you choose.",
            ),
            about(
                "console.testRun",
                icons::BEAKER,
                "Runs a piece of code once and checks what it left.",
            )
            .live(),
            about(
                "console.codeCoverage",
                icons::COVERAGE,
                "Lists the code that ran, and what is new since a moment you mark.",
            )
            .live(),
        ],
    ),
    (
        "Labels",
        &[
            about(
                "console.openLabelManager",
                icons::TAG,
                "Names for addresses, in sets for each game.",
            ),
            about(
                "console.functionSignatures",
                icons::SYMBOL_NAMESPACE,
                "Finds functions you know from one game in another.",
            ),
        ],
    ),
    (
        "Saves and snapshots",
        &[
            about(
                "console.snapshotManager",
                icons::DEVICE_CAMERA,
                "Keeps memory and the screen as they are now, to compare or go back to.",
            ),
            about(
                "console.memoryCardBrowser",
                icons::SAVE,
                "The saves on a memory card: export, import and delete them.",
            ),
            about(
                "console.hddBrowser",
                icons::SERVER,
                "The games and files on a PS2 hard disk image, to look at or export.",
            ),
            about(
                "console.setup",
                icons::PLUG,
                "Memory cards and disks: make, insert and eject them.",
            )
            .part("storage", "Memory Cards & Storage"),
        ],
    ),
    (
        "Online",
        &[
            about(
                "ps2Online.servers",
                icons::SERVER,
                "Runs a game server on this PC to play online with.",
            ),
            about(
                "network.packetViewer",
                icons::RADIO_TOWER,
                "Shows what the game sends and receives.",
            ),
            about(
                "debugCommands.show",
                icons::DEBUG_CONSOLE,
                "Your bots and scripts, run on the game with a click.",
            ),
        ],
    ),
    (
        "Console",
        &[
            about(
                "console.openGame",
                icons::DEVICE_DESKTOP,
                "The game's screen, to play it here.",
            )
            .live(),
            about(
                "console.controller",
                icons::GAME,
                "Presses buttons in the game and builds button codes.",
            )
            .live(),
            about(
                "console.setup",
                icons::SETTINGS_GEAR,
                "Controllers, memory cards and accessories.",
            ),
            about(
                "console.compatibility",
                icons::PASS,
                "How well each game runs, and your notes on it.",
            ),
            about(
                "packs.show",
                icons::EXTENSIONS,
                "The consoles Studio knows; add or turn off some.",
            ),
            about(
                "console.showOutput",
                icons::OUTPUT,
                "What the emulator writes while it runs.",
            ),
        ],
    ),
];

/// The group of the pages nothing is said of above.
const MORE: &str = "More";

#[derive(Clone)]
struct Tool {
    command: SharedString,
    arg: Option<&'static str>,
    name: SharedString,
    icon: Glyph,
    line: SharedString,
    key: Option<String>,
    live: bool,
    /// Its command runs now.
    enabled: bool,
}

/// Every tool there is, in its group. One whose feature is not in this build is left out.
fn tools(cx: &App) -> Vec<(&'static str, Vec<Tool>)> {
    let pages = menus::submenu_entries(cx, "view", super::EMULATOR_MENU);
    let title = |id: &str| {
        pages
            .iter()
            .find(|(command, _)| command == id)
            .map(|(_, title)| title.clone())
    };
    let mut out: Vec<(&'static str, Vec<Tool>)> = GROUPS
        .iter()
        .map(|(group, list)| {
            let list = list.iter().filter_map(|a| {
                let command = commands::get(cx, a.command)?;
                Some(Tool {
                    name: match a.name {
                        Some(name) => name.into(),
                        None => title(a.command).unwrap_or_else(|| command.title.clone()),
                    },
                    command: a.command.into(),
                    arg: a.arg,
                    icon: a.icon,
                    line: a.line.into(),
                    key: keybindings::label(cx, a.command),
                    live: a.live,
                    enabled: command.is_enabled(cx),
                })
            });
            (*group, list.collect())
        })
        .collect();
    let known = |id: &str| {
        GROUPS
            .iter()
            .any(|(_, list)| list.iter().any(|a| a.command == id))
    };
    let more = pages.iter().filter(|(id, _)| !known(id) && *id != TOOLS);
    let more = more.filter_map(|(id, title)| {
        let command = commands::get(cx, id)?;
        Some(Tool {
            command: id.clone(),
            arg: None,
            name: title.clone(),
            icon: icons::TOOLS,
            line: command.label(),
            key: keybindings::label(cx, id),
            live: false,
            enabled: command.is_enabled(cx),
        })
    });
    out.push((MORE, more.collect()));
    out.retain(|(_, list)| !list.is_empty());
    out
}

/// Whether every word typed is in the tool's name, line or group.
fn matches(query: &str, group: &str, name: &str, line: &str) -> bool {
    let text = format!("{group} {name} {line}").to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| text.contains(w))
}

pub struct ToolsPage {
    focus: FocusHandle,
    filter: Entity<InputState>,
    _subscription: Subscription,
}

impl ToolsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Find a tool…"));
        let subscription = cx.subscribe_in(
            &filter,
            window,
            |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::Change => cx.notify(),
                // The first one found.
                InputEvent::PressEnter { .. } => {
                    let found = this.found(cx).into_iter().flat_map(|(_, list)| list);
                    if !this.filter.read(cx).value().trim().is_empty()
                        && let Some(tool) = found.into_iter().find(|t| t.enabled)
                    {
                        open(&tool, window, cx);
                    }
                }
                _ => {}
            },
        );
        Self {
            focus: cx.focus_handle(),
            filter,
            _subscription: subscription,
        }
    }

    /// The tools the filter leaves.
    fn found(&self, cx: &App) -> Vec<(&'static str, Vec<Tool>)> {
        let query = self.filter.read(cx).value();
        let mut found = tools(cx);
        for (group, list) in &mut found {
            list.retain(|t| matches(&query, group, &t.name, &t.line));
        }
        found.retain(|(_, list)| !list.is_empty());
        found
    }
}

fn open(tool: &Tool, window: &mut Window, cx: &mut App) {
    commands::execute_with(tool.command.clone(), tool.arg.map(Into::into), window, cx);
}

impl Focusable for ToolsPage {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.filter.focus_handle(cx)
    }
}

fn card(tool: Tool, connected: bool) -> impl IntoElement {
    let waiting = tool.live && !connected;
    let enabled = tool.enabled;
    let id = format!("tool-{}-{}", tool.command, tool.arg.unwrap_or_default());
    div()
        .id(SharedString::from(id))
        .flex()
        .gap(px(10.))
        .w(px(284.))
        .min_h(px(74.))
        .p(px(10.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme::widget_border())
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::list_hover()))
        })
        .when(!enabled, |d| {
            d.tooltip(|window, cx| Tooltip::new("Start an emulator to open it").build(window, cx))
        })
        .child(
            icon(tool.icon, px(20.))
                .flex_none()
                .when(waiting, |i| i.opacity(0.5)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .when(waiting, |d| d.text_color(theme::description_foreground()))
                                .child(tool.name.clone()),
                        )
                        .children(tool.key.clone().map(parts::kbd)),
                )
                .child(muted(tool.line.clone()))
                .when(waiting, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .text_color(rgb(0xcca700))
                            .child(icon(icons::PLUG, px(12.)).text_color(rgb(0xcca700)))
                            .child("Needs an emulator"),
                    )
                }),
        )
        .on_click(move |_, window, cx| {
            if enabled {
                open(&tool, window, cx)
            }
        })
}

impl Render for ToolsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = target::is_connected(cx);
        let found = self.found(cx);
        div()
            .id("tools-page")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(12.))
                    .px(px(18.))
                    .pt(px(18.))
                    .pb(px(12.))
                    .child(
                        page::header(
                            "Tools",
                            "Everything Studio does for a game, by what it is for.",
                        )
                        .flex_1(),
                    )
                    .when(!connected, |d| {
                        d.child(
                            parts::primary_button("tools-start", "Start Emulator…")
                                .cursor_pointer()
                                .on_click(|_, window, cx| {
                                    commands::execute("console.startConfiguration", window, cx)
                                }),
                        )
                    })
                    .child(div().w(px(220.)).child(Input::new(&self.filter).small())),
            )
            .child(
                div()
                    .id("tools-list")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(18.))
                    .px(px(18.))
                    .pb(px(24.))
                    .overflow_y_scroll()
                    .when(found.is_empty(), |d| {
                        d.child(muted("No tool has all of these words."))
                    })
                    .children(found.into_iter().map(|(group, list)| {
                        div()
                            .flex()
                            .flex_col()
                            .flex_none()
                            .gap(px(8.))
                            .child(section_title(group))
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(10.))
                                    .children(list.into_iter().map(|t| card(t, connected))),
                            )
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{commands::Command, menus::MenuEntry};

    #[gpui_kit::test]
    fn tools_are_named_as_their_menu_entries(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            for (id, title) in [
                ("console.setup", "Console Setup (Controllers…)"),
                ("console.codePorter", "Code Porter"),
                ("other.page", "Other"),
                (TOOLS, "Tools"),
            ] {
                commands::register(cx, Command::new(id, title, |_, _| {}));
            }
            commands::register(
                cx,
                Command::new("console.openMemory", "Memory", |_, _| {}).enabled(|_| false),
            );
            for (command, title) in [
                ("console.setup", "Console Setup"),
                ("other.page", "Another Page"),
                ("gone.page", "Not in this build"),
                (TOOLS, "Tools"),
            ] {
                menus::register(
                    cx,
                    MenuEntry::new("view", "1_game", 1., command)
                        .title(title)
                        .in_submenu(super::super::EMULATOR_MENU),
                );
            }
            keybindings::register(cx, "ctrl+m", "console.openMemory");
            let shown: Vec<String> = tools(cx)
                .iter()
                .map(|(group, list)| {
                    let names: Vec<&str> = list.iter().map(|t| t.name.as_ref()).collect();
                    format!("{group}: {}", names.join(", "))
                })
                .collect();
            assert_eq!(
                shown,
                [
                    "Cheats: Code Porter",
                    "Memory: Memory",
                    "Saves and snapshots: Memory Cards & Storage",
                    "Console: Console Setup",
                    // A page without a line here, last. The Tools page does not list itself.
                    "More: Another Page",
                ]
            );
            let memory = &tools(cx)[1].1[0];
            assert!(memory.live && !memory.enabled);
            assert_eq!(memory.key.as_deref(), Some("Ctrl+M"));
        });
    }

    #[test]
    fn finds_tools_by_any_words() {
        let found = |q: &str| matches(q, "Cheats", "Cheat Scanner", "Finds where a value is kept.");
        assert!(found(""));
        assert!(found("scan"));
        assert!(found("value FIND"));
        assert!(found("cheats kept"));
        assert!(!found("scan disc"));
    }

    #[test]
    fn no_tool_is_listed_twice() {
        let mut all: Vec<_> = GROUPS
            .iter()
            .flat_map(|(_, list)| list.iter().map(|a| (a.command, a.arg)))
            .collect();
        let n = all.len();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), n);
    }
}
