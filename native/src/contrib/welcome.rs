//! The Welcome page (`web/src/contrib/welcome/welcome.tsx`): opens at startup when no other editor is open; its
//! links run commands.

use gpui_kit::{
    App, AppContext, Context, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, relative,
};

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

struct Welcome;

impl Render for Welcome {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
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

        div().id("welcome").size_full().overflow_y_scroll().flex().justify_center().child(
            div()
                .w_full()
                .max_w(px(820.))
                .px(px(40.))
                .py(px(60.))
                .child(div().text_size(px(36.)).line_height(px(48.)).child("Code Designer"))
                .child(
                    div()
                        .mt(px(4.))
                        .mb(px(40.))
                        .text_size(px(20.))
                        .text_color(theme::description_foreground())
                        .child("A PlayStation 2 debugger workbench for Ps2Emulator"),
                )
                .child(h2("Start"))
                .child(link("w-new", icons::NEW_FILE, "New File...", Some("Ctrl+N"), "workbench.action.files.newUntitledFile"))
                .child(link("w-open", icons::GO_TO_FILE, "Open File...", Some("Ctrl+O"), "workbench.action.files.openFile"))
                .child(link("w-folder", icons::FOLDER_OPENED, "Open Folder...", None, "workbench.action.files.openFolder"))
                .child(link("w-term", icons::TERMINAL, "New Terminal", Some("Ctrl+Shift+`"), "workbench.action.terminal.new"))
                .child(link("w-cmds", icons::SYMBOL_MISC, "Show All Commands", Some("Ctrl+Shift+P"), "workbench.action.showCommands"))
                .child(link("w-settings", icons::SETTINGS_GEAR, "Settings", Some("Ctrl+,"), "workbench.action.openSettings"))
                .child(h2("Coming over from Code Designer"))
                .child(
                    div()
                        .max_w(px(560.))
                        .line_height(relative(1.6))
                        .text_color(theme::description_foreground())
                        .child(
                            "Features move into this workbench one at a time, starting with the debugger and its memory \
                             regions, talking to Ps2Emulator's debug server directly.",
                        ),
                ),
        )
    }
}

pub fn activate(cx: &mut App) {
    contributions::register_editor_type(cx, WELCOME, |_, _, cx| {
        EditorInstance::new(cx.new(|_| Welcome))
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
