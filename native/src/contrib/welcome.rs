//! The Welcome page (`web/src/contrib/welcome/welcome.tsx`): buttons that start something, the games and folders
//! opened last, then links that run commands and what Code Designer Studio does, with the animated FATALITY
//! Development banner at the top. Opens at startup when no other editor is open.

use std::path::PathBuf;

use gpui_kit::{
    AnyElement, App, AppContext, Context, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window,
    div, img, prelude::FluentBuilder, px, relative,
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

/// What Code Designer Studio does, a line each: (title, what it means).
const FEATURES: [(&str, &str); 6] = [
    (
        "Debug games live",
        "Launch a game in its emulator or attach to one that's running, then pause, step and break on any CPU.",
    ),
    (
        "See inside the machine",
        "Follow the code as it runs, browse every memory region and hardware register, and label what you find.",
    ),
    (
        "Make codes",
        "Hunt values with the scanner, compare snapshots, write cheats in Code Designer Script and build Joker activators.",
    ),
    (
        "Play while you work",
        "The game's picture, its controllers and memory cards, box art and private online servers, all in one window.",
    ),
    (
        "AI assistance built in",
        "Ask Claude about the code in front of you, or let it read the screen and drive the emulator and debugger for you.",
    ),
    (
        "A pack for every console",
        "PS2, DS, Xbox and more: each console is a pack you install, with its emulators, settings and launch setups.",
    ),
];

/// The newest games and folders the page shows; the commands beside them list the rest.
const GAMES: usize = 7;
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

/// A start button: the first is what most come for.
fn start(
    id: &'static str,
    glyph: Glyph,
    label: &'static str,
    command: &'static str,
    main: bool,
) -> AnyElement {
    page::tool(id, glyph, Some(label.into()), true, main)
        .h(px(30.))
        .px(px(12.))
        .gap(px(6.))
        .tooltip(command_tooltip(label, command))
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

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.banner.take(window.scale_factor(), cx);
        let drawn = self.banner.drawn_width.clone();
        let banner = div()
            .relative()
            .w_full()
            .aspect_ratio(welcome_banner::WIDTH / welcome_banner::HEIGHT)
            .rounded(px(8.))
            .overflow_hidden()
            .bg(gpui_kit::rgb(0x060d16))
            .border_1()
            .border_color(theme::widget_border())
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
        // The box is as wide as the banner gets, so that its height is the banner's: no gap under it in a wide page.
        let banner = div().max_w(px(welcome_banner::WIDTH)).child(banner);
        let head = div().child(banner).child(
            div()
                .mt(px(20.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(26.))
                        .line_height(px(32.))
                        .child("Code Designer Studio"),
                )
                .child(page::muted(
                    "Play retro console games, step through their code, and build your own.",
                ))
                .child(
                    div()
                        .mt(px(8.))
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(start(
                            "w-start",
                            icons::DEBUG_START,
                            "Start Emulator…",
                            "console.startConfiguration",
                            true,
                        ))
                        .child(start(
                            "w-folder",
                            icons::FOLDER_OPENED,
                            "Open Folder…",
                            "workbench.action.files.openFolder",
                            false,
                        ))
                        .child(start(
                            "w-workspace",
                            icons::GAME,
                            "New Console Workspace…",
                            "console.newWorkspace",
                            false,
                        ))
                        .child(start(
                            "w-tools",
                            icons::TOOLS,
                            "All Tools",
                            "console.tools",
                            false,
                        )),
                ),
        );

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
        let feature = |(title, text): (&'static str, &'static str)| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .w(px(340.))
                .child(div().child(title))
                .child(
                    page::muted(text)
                        .text_size(px(12.5))
                        .line_height(relative(1.5)),
                )
        };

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
                    .max_w(px(900.))
                    .px(px(32.))
                    .py(px(24.))
                    .child(head)
                    .child(section(
                        "Recent Games",
                        recent_games::any()
                            .then_some(("All Recent Games…", "console.startRecentGame")),
                    ))
                    .child(games)
                    .child(section(
                        "Recent Folders",
                        more_folders.then_some(("More…", "workbench.action.openRecent")),
                    ))
                    .child(folders)
                    .child(section("More to Start With", None))
                    .child(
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
                    )
                    .child(section("What It Does", None))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_x(px(32.))
                            .gap_y(px(16.))
                            .children(FEATURES.map(feature)),
                    ),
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
