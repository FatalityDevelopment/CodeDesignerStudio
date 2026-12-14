//! Code Designer Studio, native: the workbench drawn with GPUI (Zed's UI framework) and gpui-component, in one
//! process with no browser window and no Node server.
//!
//! Layout as the web build (`web/src`): `base` has no workbench knowledge, `platform` holds the registries,
//! `workbench` renders what is registered, and every feature lives in `contrib` and only uses `platform`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod base;
mod contrib;
mod platform;
mod theme;
mod workbench;

fn main() {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            theme::apply(cx);
            contrib::activate_contributions(cx);
            workbench::title_bar::install_menus(cx);
            workbench::open_window(cx, |window, cx| {
                contrib::welcome::open_startup_editor(window, cx);
                // For trying commands at startup without clicking (development): STUDIO_RUN_COMMAND=<id>[;<id>...],
                // with STUDIO_RUN_ARG for the first one's argument (a path for workbench.action.files.openPath).
                if let Ok(ids) = std::env::var("STUDIO_RUN_COMMAND") {
                    let mut arg = std::env::var("STUDIO_RUN_ARG").ok().map(Into::into);
                    for id in ids.split(';').map(str::trim).filter(|id| !id.is_empty()) {
                        platform::commands::execute_with(id.to_owned(), arg.take(), window, cx);
                    }
                }
            });
            cx.activate(true);
        });
}
