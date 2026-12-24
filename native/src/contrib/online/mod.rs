//! Online play: a game's private online servers (the PS2's, from PS2Online: [`service`]) and the Packet Viewer, for their
//! traffic and the emulated console's.

pub mod packets;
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
    commands::register(
        cx,
        Command::new(
            "network.packetViewer",
            "Packet Viewer",
            packets::viewer::show,
        )
        .category("Network"),
    );
    service::activate(cx);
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
}
