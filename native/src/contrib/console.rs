//! Run and Debug (`web/src/contrib/console/console.tsx`) and Consoles (`web/src/contrib/packs/packs.tsx`): the
//! containers and panes as the web build has them. Their content (the debugger, packs) has not moved to the
//! native workbench yet, and each pane says so.

use gpui_kit::{AnyElement, App, IntoElement, ParentElement, Styled, div, px, relative};

use crate::{
    base::icons,
    platform::contributions::{self, Location, View, ViewContainer},
    theme,
};

fn not_yet(what: &'static str) -> impl Fn(&mut gpui_kit::Window, &mut App) -> AnyElement {
    move |_, _| {
        div()
            .px(px(20.))
            .py(px(6.))
            .line_height(relative(1.4))
            .text_color(theme::description_foreground())
            .child(format!("{what} has not moved to the native workbench yet."))
            .into_any_element()
    }
}

pub fn activate(cx: &mut App) {
    contributions::register_view_container(
        cx,
        ViewContainer {
            id: "run",
            title: "Run and Debug",
            icon: icons::DEBUG_ALT,
            location: Location::Sidebar,
            order: 3,
        },
    );
    let panes = [
        ("console.target", "Emulator", false, "The emulator view"),
        (
            "console.registers",
            "Registers",
            false,
            "The registers view",
        ),
        (
            "console.breakpoints",
            "Breakpoints",
            false,
            "The breakpoints view",
        ),
        ("console.memoryMap", "Memory Map", true, "The memory map"),
        ("console.modules", "Modules", true, "The modules view"),
        ("console.cheats", "Cheats", false, "The cheats view"),
    ];
    for (order, (id, name, collapsed, what)) in panes.into_iter().enumerate() {
        let view = View::new(id, "run", name, not_yet(what)).order(order as i32);
        contributions::register_view(cx, if collapsed { view.collapsed() } else { view });
    }

    contributions::register_view_container(
        cx,
        ViewContainer {
            id: "consoles",
            title: "Consoles",
            icon: icons::GAME,
            location: Location::Sidebar,
            order: 4,
        },
    );
    contributions::register_view(
        cx,
        View::new(
            "packs.list",
            "consoles",
            "Console Packs",
            not_yet("Console Packs"),
        ),
    );
}
