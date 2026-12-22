//! Code Hunter: Claude finds a value in the running game (health, ammo, money…) and makes a cheat for it. Say what
//! to find and what you know about it; Start Hunting opens a chat with a plan for Claude, who works through the
//! emulator's debugger tools: scans, narrowing as the value changes, writing candidates to see which one the game
//! shows, pointers when it moves, and the code that writes it. Claude answers with the address and the codes.

use gpui_kit::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    component::{
        Sizable,
        input::{Input, InputState},
    },
    div,
    prelude::FluentBuilder,
    px,
};

use super::{
    hook_wizard::{heading, note, tool},
    target,
};
use crate::{
    base::{
        icons::{self, icon},
        storage,
    },
    platform::{commands, contributions::EditorInput},
    theme, workbench,
};

pub const CODE_HUNTER: &str = "console.codeHunter";

/// What can be hunted, and what the cheat usually does with it.
pub const TARGETS: [(&str, &str); 6] = [
    ("Health", "keeps it full"),
    ("Ammo", "keeps it full"),
    ("Money", "sets it high"),
    ("Lives", "keeps them up"),
    ("Timer", "stops it"),
    ("Something else", "does what I describe"),
];

pub fn show(window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(
        EditorInput {
            type_id: CODE_HUNTER,
            resource: "console-code-hunter".into(),
            title: "Code Hunter".into(),
            icon: icons::TARGET,
            description: None,
        },
        true,
        window,
        cx,
    );
}

/// What the user told the hunter.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hunt {
    pub target: String,
    pub describe: String,
    pub value_now: String,
    pub how_to_change: String,
    pub cheat: String,
    pub press_buttons: bool,
    pub game: String,
    /// The console's id ("ps2", "nds", "xbox"); empty is the PS2.
    pub console: String,
}

/// The emulator's debugger tools a hunt uses, by console (each emulator's MCP server names its own).
struct Tools {
    scan: String,
    results: String,
    end: Option<String>,
    write: String,
    screenshot: String,
    pointers: String,
    check: Option<String>,
    watch: String,
    buttons: String,
    status: String,
    frame: String,
    memory: &'static str,
    codes: &'static str,
}

fn tools(console: &str) -> Tools {
    let p = match console {
        "" | "ps2" => "ps2",
        "nds" => "nds",
        "xbox" => "xbox",
        other => other,
    };
    let t = |name: &str| format!("{p}_{name}");
    match p {
        "ps2" => Tools {
            scan: t("scan"),
            results: t("scan_results"),
            end: Some(t("end_scan")),
            write: t("write_memory"),
            screenshot: t("screenshot"),
            pointers: t("find_pointers"),
            check: Some(t("check_pointers")),
            watch: t("set_watchpoint"),
            buttons: "ps2_press, ps2_hold, ps2_release".into(),
            status: t("status"),
            frame: t("frame_advance"),
            memory: "EE RAM",
            codes: "PS2 raw codes (2aaaaaaa vvvvvvvv for a word, 1aaaaaaa 0000vvvv for a half, 0aaaaaaa 000000vv for a byte)",
        },
        "nds" => Tools {
            scan: "nds_search_start, then nds_search_next".into(),
            results: t("search_results"),
            end: None,
            write: t("write_memory"),
            screenshot: t("screenshot"),
            pointers: t("find_pointers"),
            check: None,
            watch: t("set_watchpoint"),
            buttons: "nds_press, nds_touch".into(),
            status: t("status"),
            frame: t("frame_advance"),
            memory: "main RAM",
            codes: "Action Replay DS codes (0aaaaaaa vvvvvvvv for a word, 1aaaaaaa 0000vvvv for a half, 2aaaaaaa 000000vv for a byte)",
        },
        "xbox" => Tools {
            scan: "xbox_search_start, then xbox_search_next".into(),
            results: t("search_results"),
            end: None,
            write: t("write_memory"),
            screenshot: t("screenshot"),
            pointers: t("find_pointers"),
            check: None,
            watch: t("set_watchpoint"),
            buttons: t("press"),
            status: t("status"),
            frame: t("frame_advance"),
            memory: "RAM",
            codes: "Xbox raw codes on linear addresses (2aaaaaaa vvvvvvvv for a word, 1aaaaaaa 0000vvvv for a half, 0aaaaaaa 000000vv for a byte)",
        },
        _ => Tools {
            scan: format!("{p}_search_start, then {p}_search_next"),
            results: t("search_results"),
            end: None,
            write: t("write_memory"),
            screenshot: t("screenshot"),
            pointers: t("find_pointers"),
            check: None,
            watch: t("set_watchpoint"),
            buttons: t("press"),
            status: t("status"),
            frame: t("frame_advance"),
            memory: "RAM",
            codes: "the console's raw codes (Studio's cheat_formats lists its formats)",
        },
    }
}

/// The message that starts Claude's hunt.
pub fn prompt(h: &Hunt) -> String {
    let what = if h.describe.trim().is_empty() {
        h.target.to_lowercase()
    } else {
        format!("{} ({})", h.target.to_lowercase(), h.describe.trim())
    };
    let mut known = Vec::new();
    if !h.value_now.trim().is_empty() {
        known.push(format!("- It shows {} now.", h.value_now.trim()));
    } else {
        known.push("- I don't know its exact value: start with an unknown-value scan.".into());
    }
    if !h.how_to_change.trim().is_empty() {
        known.push(format!("- It changes when I {}.", h.how_to_change.trim()));
    }
    let t = tools(&h.console);
    let changing = if h.press_buttons {
        format!(
            "change it yourself with the controller ({}), or ask me to when you can't",
            t.buttons
        )
    } else {
        "ask me to change it in the game and wait for me to say it's done (don't press buttons yourself)".to_owned()
    };
    let cheat = if h.cheat.trim().is_empty() {
        "keeps it at a good value".to_owned()
    } else {
        h.cheat.trim().to_owned()
    };
    let check = t
        .check
        .as_ref()
        .map(|c| format!(" and check it with {c}"))
        .unwrap_or_default();
    let end = t
        .end
        .as_ref()
        .map(|e| format!("\n7. When you are done, end the scan with {e}."))
        .unwrap_or_default();
    format!(
        "Find where the game keeps my {what} in memory, and make a cheat that {cheat}.\n\
         \n\
         The game running in the emulator: {game}.\n\
         What I know:\n\
         {known}\n\
         \n\
         Use the emulator's debugger tools, and Code Designer Studio's (studio_status, label_*, cheat_*, progress_*):\n\
         1. progress_list, in case this was hunted before; then {status} and {screenshot} to see where the game is.\n\
         2. Scan {memory} with {scan} (an exact value when I gave one; 32-bit first, then 16-bit, 8-bit or float if nothing fits). Then {changing}, and scan again for the new value (or increased, decreased, changed, unchanged) until only a few addresses are left ({results} lists them). Let the game run between scans; {frame} is fine for small changes.\n\
         3. Check each candidate: write a different value with {write}, then {screenshot} to see whether the game shows it. Put back any value that was wrong.\n\
         4. If the address moves (a new level, a respawn), find a pointer to it with {pointers}{check}.\n\
         5. If a constant write fights the game (it keeps resetting it), find the instruction that writes it ({watch} with write access) and say what a code change there would do (code_listing shows it with Studio's labels).\n\
         6. Name the address with label_add, check the cheat compiles with cheat_compile and keep it with cheat_add, and save what you found with progress_save.{end}\n\
         \n\
         Answer with: the address and its type, how you proved it, and the cheat as {codes} in a code block, ready to paste into the Cheat Manager. The emulator's cheat engine has no pointer codes, so when the address moves, give the pointer path as well.",
        game = if h.game.is_empty() {
            "the game that is running"
        } else {
            h.game.as_str()
        },
        known = known.join("\n"),
        status = t.status,
        screenshot = t.screenshot,
        memory = t.memory,
        scan = t.scan,
        results = t.results,
        frame = t.frame,
        write = t.write,
        pointers = t.pointers,
        watch = t.watch,
        codes = t.codes,
    )
}

pub struct CodeHunter {
    focus: FocusHandle,
    target: usize,
    describe: Entity<InputState>,
    value_now: Entity<InputState>,
    how: Entity<InputState>,
    cheat: Entity<InputState>,
    press_buttons: bool,
}

fn field(
    key: &'static str,
    placeholder: &'static str,
    window: &mut Window,
    cx: &mut Context<CodeHunter>,
) -> Entity<InputState> {
    let state = cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(placeholder);
        s.set_value(storage::get_string(key).unwrap_or_default(), window, cx);
        s
    });
    cx.subscribe(
        &state,
        move |_, s, e: &gpui_kit::component::input::InputEvent, cx| {
            if matches!(e, gpui_kit::component::input::InputEvent::Change) {
                storage::set_soon(cx, key, s.read(cx).value().to_string());
            }
        },
    )
    .detach();
    state
}

impl CodeHunter {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            target: storage::get_string("codeHunter.target")
                .and_then(|t| t.parse().ok())
                .filter(|t| *t < TARGETS.len())
                .unwrap_or(0),
            describe: field(
                "codeHunter.describe",
                "Where it shows, how it looks: the red bar at the top left",
                window,
                cx,
            ),
            value_now: field(
                "codeHunter.valueNow",
                "100 (leave empty if it's a bar)",
                window,
                cx,
            ),
            how: field("codeHunter.how", "get hit by an enemy", window, cx),
            cheat: field("codeHunter.cheat", "keeps it full", window, cx),
            press_buttons: storage::get_string("codeHunter.pressButtons").as_deref()
                == Some("true"),
        }
    }

    fn hunt(&self, cx: &App) -> Hunt {
        let text = |s: &Entity<InputState>| s.read(cx).value().to_string();
        let game = target::description(cx)
            .and_then(|d| d.game.as_ref())
            .map(|g| match (g.title.is_empty(), g.serial.is_empty()) {
                (false, false) => format!("{} ({})", g.title, g.serial),
                (false, true) => g.title.clone(),
                _ => g.serial.clone(),
            })
            .unwrap_or_default();
        let cheat = text(&self.cheat);
        Hunt {
            target: TARGETS[self.target].0.to_owned(),
            describe: text(&self.describe),
            value_now: text(&self.value_now),
            how_to_change: text(&self.how),
            cheat: if cheat.trim().is_empty() {
                TARGETS[self.target].1.to_owned()
            } else {
                cheat
            },
            press_buttons: self.press_buttons,
            game,
            console: super::cheats::console_id(cx),
        }
    }

    fn start(&self, window: &mut Window, cx: &mut App) {
        let text = prompt(&self.hunt(cx));
        commands::execute_with(
            "workbench.action.chat.open",
            Some(SharedString::from(text)),
            window,
            cx,
        );
    }
}

/// Whether chats have the emulator's debugger tools: a server for it, not switched off (MCP Servers' In chat).
fn emulator_tools_in_chat(cx: &App) -> bool {
    let off = crate::platform::configuration::get(cx, "chat.disabledMcpServers");
    let off: Vec<&str> = off
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).collect())
        .unwrap_or_default();
    super::launch::emulator_mcp_servers(cx)
        .iter()
        .any(|(name, ..)| !off.contains(&name.as_str()))
}

impl Focusable for CodeHunter {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CodeHunter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = target::is_connected(cx);
        let mut chips = div().flex().flex_wrap().gap(px(6.));
        for (i, (name, _)) in TARGETS.iter().enumerate() {
            let on = i == self.target;
            chips = chips.child(
                div()
                    .id(("hunt-target", i))
                    .px(px(10.))
                    .py(px(3.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if on {
                        theme::focus_border()
                    } else {
                        theme::input_border()
                    })
                    .when(on, |d| {
                        d.bg(theme::button_bg()).text_color(theme::button_fg())
                    })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(*name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.target = i;
                        storage::set("codeHunter.target", i.to_string());
                        cx.notify();
                    })),
            );
        }
        let row = |label: &'static str, input: &Entity<InputState>| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(
                    div()
                        .text_color(theme::description_foreground())
                        .child(label),
                )
                .child(Input::new(input).small())
        };
        let press = self.press_buttons;
        let preview = prompt(&self.hunt(cx));
        div()
            .id("code-hunter")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .p(px(18.))
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground())
            .child(
                div()
                    .max_w(px(720.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(12.))
                            .child(div().text_size(px(20.)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Code Hunter"))
                            .child(div().text_color(theme::description_foreground()).child(
                                "Claude finds a value in the running game and makes a cheat for it.",
                            )),
                    )
                    .child(div().flex().flex_col().gap(px(6.)).child(heading("1. What to find")).child(chips))
                    .child(row("Describe it", &self.describe))
                    .child(heading("2. What you know"))
                    .child(row("Its value now", &self.value_now))
                    .child(row("It changes when I…", &self.how))
                    .child(row("The cheat…", &self.cheat))
                    .child(
                        div()
                            .id("hunt-press")
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(16.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(3.))
                                    .border_1()
                                    .border_color(theme::input_border())
                                    .bg(theme::input_bg())
                                    .when(press, |d| d.child(icon(icons::CHECK, px(14.)))),
                            )
                            .child("Claude may press the controller's buttons to change the value")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.press_buttons = !press;
                                storage::set("codeHunter.pressButtons", (!press).to_string());
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                tool("hunt-start", icons::SPARKLE, "Start Hunting", connected)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if connected {
                                            this.start(window, cx)
                                        }
                                    })),
                            )
                            .child(note(
                                if connected {
                                    "Opens a new chat. Claude uses the emulator's debugger tools, so keep the game running."
                                } else {
                                    "Start the game first: Claude hunts in its memory."
                                },
                                None,
                            )),
                    )
                    .when(!emulator_tools_in_chat(cx), |d| {
                        d.child(note(
                            "Chats don't have the emulator's debugger tools: set the emulator's path, and keep its server's In chat switch on in MCP Servers. Claude cannot search the game's memory without them.",
                            Some(0xcca700),
                        ))
                    })
                    .child(heading("What Claude is asked"))
                    .child(
                        div()
                            .p(px(8.))
                            .rounded(px(2.))
                            .bg(gpui_kit::rgb(0x181818))
                            .text_size(px(12.))
                            .text_color(theme::description_foreground())
                            .children(preview.lines().map(|l| div().min_h(px(14.)).child(l.to_owned())).collect::<Vec<_>>()),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_claude_to_hunt_with_what_is_known() {
        let p = prompt(&Hunt {
            target: "Health".into(),
            describe: "the red bar".into(),
            value_now: "100".into(),
            how_to_change: "get shot".into(),
            cheat: "keeps it full".into(),
            press_buttons: false,
            game: "SOCOM II (SCUS-97275)".into(),
            console: "ps2".into(),
        });
        assert!(p.starts_with("Find where the game keeps my health (the red bar) in memory, and make a cheat that keeps it full."));
        assert!(p.contains("The game running in the emulator: SOCOM II (SCUS-97275)."));
        assert!(p.contains("- It shows 100 now."));
        assert!(p.contains("- It changes when I get shot."));
        assert!(p.contains("don't press buttons yourself"));
        let q = prompt(&Hunt {
            target: "Ammo".into(),
            press_buttons: true,
            ..Default::default()
        });
        assert!(q.contains("unknown-value scan"));
        assert!(q.contains("ps2_press"));
        assert!(q.contains("the game that is running"));
        let ds = prompt(&Hunt {
            target: "Lives".into(),
            press_buttons: true,
            console: "nds".into(),
            ..Default::default()
        });
        assert!(
            ds.contains("nds_search_start")
                && ds.contains("nds_press")
                && ds.contains("Action Replay DS")
        );
        assert!(!ds.contains("ps2_"));
        let xbox = prompt(&Hunt {
            console: "xbox".into(),
            ..Default::default()
        });
        assert!(xbox.contains("xbox_find_pointers") && !xbox.contains("check_pointers"));
    }
}
