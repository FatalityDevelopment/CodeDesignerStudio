//! The Welcome page: the animated FATALITY Development banner with the ways to start beside it, the games opened
//! last, the folders opened last next to links that run commands, what Code Designer Studio does, and
//! FatalityDevelopment's sites. Opens at startup when no other editor is open.

use std::path::PathBuf;

use gpui_kit::{
    AnyElement, App, AppContext, Context, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window,
    div, img, prelude::FluentBuilder, px, relative, rgb,
};

use super::{
    console::recent_games,
    recent_folders,
    welcome_banner::{self, Banner},
};

use crate::{
    base::{
        gone,
        icons::{self, Glyph, icon16},
    },
    platform::{
        commands::{self, Command},
        contributions::{self, EditorInput, EditorInstance},
        menus::{self, MenuEntry},
    },
    theme,
    workbench::{
        editors, page,
        parts::{action_button, command_tooltip, kbd},
    },
};

pub const WELCOME: &str = "workbench.welcome";

pub fn input() -> EditorInput {
    EditorInput {
        type_id: WELCOME,
        resource: "welcome".into(),
        title: "Welcome".into(),
        icon: icons::HOME,
        description: None,
    }
}

struct Welcome {
    banner: Banner,
}

/// What Code Designer Studio does, a line each: (icon, title, what it means).
const FEATURES: [(Glyph, &str, &str); 6] = [
    (
        icons::DEBUG_ALT,
        "Debug games live",
        "Launch a game in its emulator or attach to one that's running, then pause, step and break on any CPU.",
    ),
    (
        icons::CHIP,
        "See inside the machine",
        "Follow the code as it runs, browse every memory region and hardware register, and label what you find.",
    ),
    (
        icons::WAND,
        "Make codes",
        "Hunt values with the scanner, compare snapshots, write cheats in Code Designer Script and build Joker activators.",
    ),
    (
        icons::GAME,
        "Play while you work",
        "The game's picture, its controllers and memory cards, box art and private online servers, all in one window.",
    ),
    (
        icons::SPARKLE,
        "AI assistance built in",
        "Ask Claude about the code in front of you, or let it read the screen and drive the emulator and debugger for you.",
    ),
    (
        icons::PACKAGE,
        "A pack for every console",
        "PS2, DS, Xbox and more: each console is a pack you install, with its emulators, settings and launch setups.",
    ),
];

/// The ways to start, the most used first: (icon, name, what it does, its command).
const STARTS: [(Glyph, &str, &str, &str); 4] = [
    (
        icons::DEBUG_START,
        "Start Emulator…",
        "Pick a game and play or debug it",
        "console.startConfiguration",
    ),
    (
        icons::FOLDER_OPENED,
        "Open Folder…",
        "Work on a project's files",
        "workbench.action.files.openFolder",
    ),
    (
        icons::GAME,
        "New Console Workspace…",
        "A game with its own settings and notes",
        "console.newWorkspace",
    ),
    (
        icons::TOOLS,
        "All Tools",
        "Every tool, console by console",
        "console.tools",
    ),
];

/// FatalityDevelopment's sites: (icon, name, where it is, its address).
const SITES: [(Glyph, &str, &str, &str); 2] = [
    (
        icons::GITHUB,
        "FatalityDevelopment",
        "GitHub",
        "https://github.com/FatalityDevelopment",
    ),
    (
        icons::GLOBE,
        "PX86 Emulator",
        "px86.net",
        "https://px86.net/",
    ),
];

/// The newest games and folders the page shows; the commands beside them list the rest.
const GAMES: usize = 9;
const FOLDERS: usize = 5;

/// A line that runs a command, with its key.
fn link(
    id: &'static str,
    glyph: Glyph,
    label: &'static str,
    keys: Option<&'static str>,
    command: &'static str,
) -> AnyElement {
    let group: SharedString = id.into();
    div()
        .id(id)
        .group(group.clone())
        .flex()
        .items_center()
        .gap(px(6.))
        .py(px(2.))
        .cursor_pointer()
        .text_color(theme::text_link())
        .child(icon16(glyph).text_color(theme::text_link()))
        .child(div().group_hover(group, |s| s.underline()).child(label))
        .when_some(keys, |d, k| d.child(div().ml(px(2.)).child(kbd(k))))
        .on_click(move |_, window, cx| commands::execute(command, window, cx))
        .into_any_element()
}

/// A section: its title, with a link to the whole list when the page shows part of it.
fn section(title: &'static str, all: Option<(&'static str, &'static str)>) -> gpui_kit::Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.))
        .mt(px(22.))
        .mb(px(8.))
        .child(page::section_title(title))
        .when_some(all, |d, (label, command)| {
            d.child(
                div()
                    .id(command)
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(theme::text_link())
                    .hover(|s| s.underline())
                    .child(label)
                    .on_click(move |_, window, cx| commands::execute(command, window, cx)),
            )
        })
}

/// A recent folder: its name, and where it is.
fn folder_row(i: usize, path: PathBuf, cx: &App) -> AnyElement {
    let (name, place) = recent_folders::name_and_place(&path);
    let missing = gone::is_gone(cx, &path);
    let group: SharedString = format!("recent-folder-{i}").into();
    let removed = path.clone();
    div()
        .id(("recent-folder", i))
        .group(group.clone())
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(24.))
        .px(px(4.))
        .mx(px(-4.))
        .rounded(px(3.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::list_hover()))
        .child(icon16(icons::FOLDER).text_color(theme::description_foreground()))
        .child(
            div()
                .flex_none()
                .max_w(px(300.))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(if missing {
                    theme::description_foreground()
                } else {
                    theme::text_link()
                })
                .child(name),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_color(theme::description_foreground())
                .child(if missing {
                    format!("{place} (missing)")
                } else {
                    place
                }),
        )
        .child(
            div().invisible().group_hover(group, |s| s.visible()).child(
                action_button(format!("remove-folder-{i}"), icons::CLOSE)
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Remove from Recent")
                            .build(w, cx)
                    })
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        recent_folders::remove(&removed, cx)
                    }),
            ),
        )
        .on_click(move |_, _, cx| recent_folders::open(path.clone(), cx))
        .into_any_element()
}

/// The banner's own colours, the same in every theme: its boxes stand beside it.
mod hud {
    pub const CYAN: u32 = 0x76dff5;
    pub const BORDER: u32 = 0x28667a;
    pub const TEXT: u32 = 0xeafaff;
    pub const FAINT: u32 = 0x8db7c5;
}

/// What a box does when it is clicked.
#[derive(Clone, Copy)]
enum Opens {
    Command(&'static str),
    Site(&'static str),
}

/// A box in the banner's style, with two bright corners: an icon, what it opens, and a line about it. The `main`
/// one stands out: it is what most come for.
fn hud_box(
    glyph: Glyph,
    name: &'static str,
    about: &'static str,
    opens: Opens,
    main: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let shade = |from: u32, to: u32| {
        gpui_kit::linear_gradient(
            135.,
            gpui_kit::linear_color_stop(rgb(from), 0.),
            gpui_kit::linear_color_stop(rgb(to), 0.72),
        )
    };
    let corner = || div().absolute().size(px(12.)).border_color(rgb(hud::CYAN));
    let (border, from, to) = if main {
        (hud::CYAN, 0x17526a, 0x0c2735)
    } else {
        (hud::BORDER, 0x0b202b, 0x09131d)
    };
    let (over_from, over_to) = if main {
        (0x1f6a88, 0x113648)
    } else {
        (0x12313e, 0x0a1b27)
    };
    div()
        .id(name)
        .relative()
        .flex()
        .items_center()
        .gap(px(14.))
        .min_h(px(58.))
        .px(px(16.))
        .py(px(8.))
        .cursor_pointer()
        .border_1()
        .border_color(rgb(border))
        .bg(shade(from, to))
        .hover(move |s| s.border_color(rgb(hud::CYAN)).bg(shade(over_from, over_to)))
        .child(icon16(glyph).text_color(rgb(hud::CYAN)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .text_size(px(14.5))
                        .text_color(rgb(hud::TEXT))
                        .child(name),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(hud::FAINT))
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(about),
                ),
        )
        .child(
            icon16(match opens {
                Opens::Command(_) => icons::ARROW_RIGHT,
                Opens::Site(_) => icons::LINK_EXTERNAL,
            })
            .text_color(rgb(hud::CYAN)),
        )
        .child(
            corner()
                .top(px(-1.))
                .left(px(-1.))
                .border_t_2()
                .border_l_2(),
        )
        .child(
            corner()
                .bottom(px(-1.))
                .right(px(-1.))
                .border_b_2()
                .border_r_2(),
        )
        .when_some(
            match opens {
                Opens::Command(command) => Some(command),
                Opens::Site(_) => None,
            },
            |d, command| d.tooltip(command_tooltip(name, command)),
        )
        .on_click(move |_, window, cx| match opens {
            Opens::Command(command) => commands::execute(command, window, cx),
            Opens::Site(url) => cx.open_url(url),
        })
}

/// One thing the program does, as a card.
fn feature((glyph, title, text): (Glyph, &'static str, &'static str)) -> gpui_kit::Div {
    div()
        .flex_1()
        .min_w(px(290.))
        .flex()
        .gap(px(12.))
        .p(px(14.))
        .rounded(px(6.))
        .border_1()
        .border_color(theme::widget_border())
        .bg(theme::editor_widget_bg())
        .child(
            div()
                .flex_none()
                .pt(px(2.))
                .child(icon16(glyph).text_color(theme::text_link())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().child(title))
                .child(
                    page::muted(text)
                        .text_size(px(12.5))
                        .line_height(relative(1.5)),
                ),
        )
}

/// A part of the page that takes half its width, or all of it in a narrow editor.
fn half(title: gpui_kit::Div, content: impl IntoElement) -> gpui_kit::Div {
    div().flex_1().min_w(px(380.)).child(title).child(content)
}

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.banner.take(window.scale_factor(), cx);
        let drawn = self.banner.drawn_width.clone();
        let banner = div()
            .relative()
            .w_full()
            .aspect_ratio(welcome_banner::WIDTH / welcome_banner::HEIGHT)
            .overflow_hidden()
            .bg(rgb(0x050a11))
            .border_1()
            .border_color(rgb(hud::BORDER))
            .when_some(self.banner.current.clone(), |d, frame| {
                d.child(img(frame).size_full().object_fit(ObjectFit::Cover))
            })
            // Frames are made at the width it is drawn, so it is never scaled without smoothing.
            .child(
                gpui_kit::canvas(
                    move |b, _, _| drawn.set(f32::from(b.size.width)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        // The ways to start stand beside the banner, as tall as it is; under it in a narrow editor.
        let starts = div()
            .flex_1()
            .min_w(px(300.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .pb(px(4.))
                    .child(
                        div()
                            .text_size(px(24.))
                            .line_height(px(30.))
                            .child("Code Designer Studio"),
                    )
                    .child(page::muted(
                        "Play retro console games, step through their code, and build your own.",
                    )),
            )
            .children(
                STARTS
                    .into_iter()
                    .enumerate()
                    .map(|(i, (glyph, name, about, command))| {
                        hud_box(glyph, name, about, Opens::Command(command), i == 0).flex_1()
                    }),
            );
        let head = div()
            .flex()
            .flex_wrap()
            .gap(px(20.))
            .child(
                div()
                    .flex_grow(1.)
                    .flex_basis(px(480.))
                    .max_w(px(welcome_banner::WIDTH))
                    .child(banner),
            )
            .child(starts);

        let games = recent_games::cards(GAMES, cx);
        let games = if games.is_empty() {
            page::muted("The games you start are kept here, to start again with a click.")
        } else {
            // One row: those that do not fit are in All Recent Games.
            div()
                .flex()
                .flex_wrap()
                .gap_x(px(12.))
                .h(px(recent_games::CARD_HEIGHT))
                .overflow_hidden()
                .children(games)
        };
        let folders = recent_folders::list();
        gone::look(cx, folders.iter().take(FOLDERS).cloned());
        let more_folders = folders.len() > FOLDERS;
        let folder_rows: Vec<AnyElement> = folders
            .into_iter()
            .take(FOLDERS)
            .enumerate()
            .map(|(i, path)| folder_row(i, path, cx))
            .collect();
        let folders = if folder_rows.is_empty() {
            page::muted("The folders you open are kept here.")
        } else {
            div().flex().flex_col().children(folder_rows)
        };

        let column = |links: Vec<AnyElement>| div().flex().flex_col().children(links);
        div()
            .id("welcome")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .justify_center()
            .items_start()
            .child(
                div()
                    .w_full()
                    .max_w(px(1180.))
                    .px(px(32.))
                    .py(px(24.))
                    .child(head)
                    .child(section(
                        "Recent Games",
                        recent_games::any()
                            .then_some(("All Recent Games…", "console.startRecentGame")),
                    ))
                    .child(games)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(40.))
                            .child(half(
                                section(
                                    "Recent Folders",
                                    more_folders
                                        .then_some(("More…", "workbench.action.openRecent")),
                                ),
                                folders,
                            ))
                            .child(half(
                                section("More to Start With", None),
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap_x(px(48.))
                                    .child(column(vec![
                                        link(
                                            "w-attach",
                                            icons::DEBUG_ALT,
                                            "Attach to Emulator…",
                                            None,
                                            "console.attach",
                                        ),
                                        link(
                                            "w-setup",
                                            icons::GAME,
                                            "Console Setup",
                                            None,
                                            "console.setup",
                                        ),
                                        link(
                                            "w-chat",
                                            icons::COMMENT_DISCUSSION,
                                            "Ask Claude",
                                            None,
                                            "workbench.action.chat.open",
                                        ),
                                    ]))
                                    .child(column(vec![
                                        link(
                                            "w-new",
                                            icons::NEW_FILE,
                                            "New File…",
                                            Some("Ctrl+N"),
                                            "workbench.action.files.newUntitledFile",
                                        ),
                                        link(
                                            "w-open",
                                            icons::GO_TO_FILE,
                                            "Open File…",
                                            Some("Ctrl+O"),
                                            "workbench.action.files.openFile",
                                        ),
                                        link(
                                            "w-term",
                                            icons::TERMINAL,
                                            "New Terminal",
                                            Some("Ctrl+Shift+`"),
                                            "workbench.action.terminal.new",
                                        ),
                                    ]))
                                    .child(column(vec![
                                        link(
                                            "w-cmds",
                                            icons::SYMBOL_MISC,
                                            "Show All Commands",
                                            Some("Ctrl+Shift+P"),
                                            "workbench.action.showCommands",
                                        ),
                                        link(
                                            "w-settings",
                                            icons::SETTINGS_GEAR,
                                            "Settings",
                                            Some("Ctrl+,"),
                                            "workbench.action.openSettings",
                                        ),
                                    ])),
                            )),
                    )
                    .child(section("What It Does", None))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(12.))
                            .children(FEATURES.map(feature)),
                    )
                    .child(section("Fatality Development", None))
                    .child(div().flex().flex_wrap().gap(px(12.)).children(SITES.map(
                        |(glyph, name, about, url)| {
                            hud_box(glyph, name, about, Opens::Site(url), false)
                                .flex_1()
                                .min_w(px(290.))
                        },
                    ))),
            )
    }
}

pub fn activate(cx: &mut App) {
    contributions::register_editor_type(cx, WELCOME, |_, _, cx| {
        EditorInstance::new(cx.new(|cx| Welcome {
            banner: Banner::new(cx),
        }))
    });
    commands::register(
        cx,
        Command::new("workbench.action.openWelcome", "Welcome", |window, cx| {
            editors::open_editor(input(), true, window, cx)
        })
        .category("Help"),
    );
    menus::register(
        cx,
        MenuEntry::new("help", "1_welcome", 0., "workbench.action.openWelcome"),
    );
}

/// Opens Welcome at startup (`openStartupEditor`).
pub fn open_startup_editor(window: &mut Window, cx: &mut App) {
    let welcome =
        crate::platform::configuration::get_string(cx, "workbench.startupEditor") == "welcomePage";
    if welcome && editors::editor_count(cx) == 0 {
        editors::open_editor(input(), true, window, cx);
    }
}
