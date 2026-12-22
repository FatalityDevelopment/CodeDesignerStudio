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
    // Claude Code starts this executable as the chat's studio MCP server: serve that, with no window.
    if contrib::chat::studio::serve_if_asked() {
        return;
    }
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            theme::apply(cx);
            contrib::activate_contributions(cx);
            cx.on_app_quit(|_| {
                base::storage::flush();
                async {}
            })
            .detach();
            workbench::title_bar::install_menus(cx);
            workbench::open_window(cx, |window, cx| {
                contrib::welcome::open_startup_editor(window, cx);
                // Files given on the command line (a console workspace double-clicked in Explorer) open in their editor.
                for arg in std::env::args().skip(1) {
                    let path = std::path::Path::new(&arg);
                    if !arg.starts_with('-') && path.is_file() {
                        contrib::files::open_file(path, true, window, cx);
                    }
                }
                // For trying commands at startup without clicking (development): STUDIO_RUN_COMMAND=<id>[;<id>...],
                // with STUDIO_RUN_ARG for the first one's argument (a path for workbench.action.files.openPath),
                // and STUDIO_RUN_DELAY_MS between them (for commands that need the one before to finish).
                if let Ok(ids) = std::env::var("STUDIO_RUN_COMMAND") {
                    let mut arg: Option<gpui_kit::SharedString> =
                        std::env::var("STUDIO_RUN_ARG").ok().map(Into::into);
                    let delay = std::env::var("STUDIO_RUN_DELAY_MS")
                        .ok()
                        .and_then(|d| d.parse::<u64>().ok())
                        .unwrap_or(0);
                    let ids: Vec<String> = ids
                        .split(';')
                        .map(str::trim)
                        .filter(|id| !id.is_empty())
                        .map(str::to_owned)
                        .collect();
                    window
                        .spawn(cx, async move |cx| {
                            for entry in ids {
                                // "id=argument" gives a command its argument; STUDIO_RUN_ARG is the first one's.
                                let (id, own) = match entry.split_once('=') {
                                    Some((id, a)) => (
                                        id.to_owned(),
                                        Some(gpui_kit::SharedString::from(a.to_owned())),
                                    ),
                                    None => (entry, None),
                                };
                                let arg = own.or_else(|| arg.take());
                                let _ = cx.update(|window, cx| {
                                    platform::commands::execute_with(id, arg, window, cx)
                                });
                                cx.background_executor()
                                    .timer(std::time::Duration::from_millis(delay))
                                    .await;
                            }
                        })
                        .detach();
                }
            });
            cx.activate(true);
        });
}
