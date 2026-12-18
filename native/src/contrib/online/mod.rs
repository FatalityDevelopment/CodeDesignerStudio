//! Online play (`web/src/contrib/online`, `network`): a game's private online servers, run by Studio from what its
//! console pack declares (`contributes.onlineServices`), the Online Servers screen with their state, and their log
//! in an Output channel of their own. Built for any game with an online service; the PS2's Medius games (SOCOM II)
//! are the first, through the PS2 pack.

pub mod packets;
pub mod servers_view;
pub mod service;

use gpui_kit::App;

use crate::platform::{
    commands::{self, Command},
    contributions,
    menus::{self, MenuEntry},
};

pub fn activate(cx: &mut App) {
    for (order, command, title) in [
        (1., "ps2Online.servers", "Online Servers"),
        (2., "network.packetViewer", "Packet Viewer"),
    ] {
        menus::register(
            cx,
            MenuEntry::new("view", "4_online", order, command)
                .title(title)
                .in_submenu(crate::contrib::console::EMULATOR_MENU),
        );
    }

    contributions::register_editor_type(cx, packets::viewer::PACKET_VIEWER, |_, window, cx| {
        packets::viewer::create(window, cx)
    });
    contributions::register_editor_type(cx, servers_view::ONLINE_SERVERS, |_, window, cx| {
        servers_view::create(window, cx)
    });
    let first = |cx: &App| service::services(cx).into_iter().next();
    let running = move |cx: &App| {
        first(cx).is_some_and(|s| {
            matches!(
                service::state(cx, &s.key),
                Some(service::RunState::Running | service::RunState::Starting)
            )
        })
    };
    for command in [
        Command::new("ps2Online.servers", "Online Servers", servers_view::show).category("Online"),
        Command::new(
            "network.packetViewer",
            "Packet Viewer",
            packets::viewer::show,
        )
        .category("Network"),
        Command::new(
            "online.startServer",
            "Start the Online Server",
            move |_, cx| {
                if let Some(s) = first(cx) {
                    service::start(&s, cx);
                }
            },
        )
        .category("Online")
        .enabled(move |cx| first(cx).is_some() && !running(cx)),
        Command::new(
            "online.stopServer",
            "Stop the Online Server",
            move |_, cx| {
                if let Some(s) = first(cx) {
                    service::stop(&s.key, cx);
                }
            },
        )
        .category("Online")
        .enabled(running),
        Command::new(
            "ps2Online.log",
            "Show the Online Servers' Log",
            move |window, cx| {
                let channel = first(cx)
                    .map(|s| s.log_channel)
                    .unwrap_or_else(|| "PS2 Online".into());
                commands::execute_with(
                    "workbench.action.output.selectChannel",
                    Some(channel.into()),
                    window,
                    cx,
                );
            },
        )
        .category("Online"),
    ] {
        commands::register(cx, command);
    }
    menus::register(
        cx,
        MenuEntry::new("run", "6_network", 1., "ps2Online.servers"),
    );
    menus::register(
        cx,
        MenuEntry::new("run", "6_network", 2., "network.packetViewer"),
    );
    menus::register(
        cx,
        MenuEntry::new("run", "6_network", 3., "debugCommands.show").title("Debug Commands"),
    );
    cx.on_app_quit(|cx| {
        service::stop_all(cx);
        async {}
    })
    .detach();
}
