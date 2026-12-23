//! What a page that needs an emulator shows while there is none: what it is for, and a button that starts one.

use gpui_kit::{AnyElement, IntoElement, SharedString, StatefulInteractiveElement, Styled};

use crate::{
    base::icons,
    platform::commands,
    workbench::{page, parts},
};

pub fn page(what: impl Into<SharedString>) -> AnyElement {
    page::empty(
        icons::DEBUG_ALT,
        what,
        Some(
            parts::primary_button("start-emulator", "Start Emulator…")
                .cursor_pointer()
                .on_click(|_, window, cx| {
                    commands::execute("console.startConfiguration", window, cx)
                })
                .into_any_element(),
        ),
    )
}
