//! The Welcome page (`web/src/contrib/welcome/welcome.tsx`): the animated FATALITY Development banner, what Code
//! Designer Studio is and does, and links that run commands. Opens at startup when no other editor is open.

use gpui_kit::{
    App, AppContext, Context, InteractiveElement, IntoElement, ObjectFit, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    prelude::FluentBuilder, px, relative,
};

use super::welcome_banner::{self, Banner};

use crate::{
    base::icons::{self, Glyph, icon16},
    platform::{
        commands::{self, Command},
        contributions::{self, EditorInput, EditorInstance},
        menus::{self, MenuEntry},
    },
    theme,
    workbench::{editors, parts::kbd},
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

impl Render for Welcome {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.banner.take(window.scale_factor(), cx);
        let drawn = self.banner.drawn_width.clone();
        let banner = div()
            .relative()
            .w_full()
            .max_w(px(welcome_banner::WIDTH))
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
        let link = |id: &'static str,
                    glyph: Glyph,
                    label: &'static str,
                    keys: Option<&'static str>,
                    command: &'static str| {
            let group: SharedString = id.into();
            div()
                .id(id)
                .group(group.clone())
                .flex()
                .items_center()
                .gap(px(6.))
                .py(px(2.))
                .text_color(theme::text_link())
                .child(icon16(glyph).text_color(theme::text_link()))
                .child(div().group_hover(group, |s| s.underline()).child(label))
                .when_some(keys, |d, k| d.child(div().ml(px(2.)).child(kbd(k))))
                .on_click(move |_, window, cx| commands::execute(command, window, cx))
        };
        let h2 = |text: &'static str| div().mt(px(24.)).mb(px(10.)).text_size(px(16.)).child(text);

        let feature = |(title, text): (&'static str, &'static str)| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .w(px(340.))
                .child(div().text_size(px(13.5)).child(title))
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(relative(1.5))
                        .text_color(theme::description_foreground())
                        .child(text),
                )
        };

        div().id("welcome").size_full().overflow_y_scroll().flex().justify_center().items_start().child(
            div()
                .w_full()
                .max_w(px(860.))
                .px(px(40.))
                .py(px(48.))
                .child(banner)
                .child(
                    div()
                        .mt(px(24.))
                        .mb(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(div().text_size(px(36.)).line_height(px(44.)).child("Code Designer Studio"))
                        .child(
                            div()
                                .max_w(px(720.))
                                .text_size(px(16.))
                                .line_height(relative(1.5))
                                .text_color(theme::description_foreground())
                                .child(
                                    "Debugging and hacking tools for retro console emulators, all in one workbench and with AI \
                                     assistance. Launch a game, step through its code, dig through its memory and \
                                     build codes.",
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(48.))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(h2("Start"))
                                .child(link("w-new", icons::NEW_FILE, "New File...", Some("Ctrl+N"), "workbench.action.files.newUntitledFile"))
                                .child(link("w-open", icons::GO_TO_FILE, "Open File...", Some("Ctrl+O"), "workbench.action.files.openFile"))
                                .child(link("w-folder", icons::FOLDER_OPENED, "Open Folder...", None, "workbench.action.files.openFolder"))
                                .child(link("w-term", icons::TERMINAL, "New Terminal", Some("Ctrl+Shift+`"), "workbench.action.terminal.new"))
                                .child(link("w-cmds", icons::SYMBOL_MISC, "Show All Commands", Some("Ctrl+Shift+P"), "workbench.action.showCommands"))
                                .child(link("w-settings", icons::SETTINGS_GEAR, "Settings", Some("Ctrl+,"), "workbench.action.openSettings")),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(h2("Play and Debug"))
                                .child(link("w-start", icons::DEBUG_START, "Start Emulator...", Some("F5"), "console.startConfiguration"))
                                .child(link("w-attach", icons::DEBUG_ALT, "Attach to Emulator...", None, "console.attach"))
                                .child(link("w-setup", icons::GAME, "Console Setup", None, "console.setup"))
                                .child(link("w-chat", icons::COMMENT_DISCUSSION, "Ask Claude", None, "workbench.action.chat.open")),
                        ),
                )
                .child(h2("What it does"))
                .child(div().flex().flex_wrap().gap_x(px(32.)).gap_y(px(16.)).children(FEATURES.map(feature))),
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
