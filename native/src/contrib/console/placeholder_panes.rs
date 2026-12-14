//! The Run and Debug panes and the Consoles container whose content has not moved to the native workbench yet
//! (the web build's cheats and console packs); each pane says so.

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
    contributions::register_view(
        cx,
        View::new(
            "console.cheats",
            "run",
            "Cheats",
            not_yet("The cheats view"),
        )
        .order(5),
    );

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
