//! Full screen for the active editor: its view alone fills the screen, with none of the workbench around it (the
//! notifications and the quick input still come up over it, and every key still works). A feature asks for it with
//! the view of its editor and draws that view as it should look there while [`is_on`]. Escape leaves it, and so does
//! anything that brings another editor forward.

use gpui_kit::{
    AnyElement, App, Context, EntityId, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};

use super::{Workbench, notifications, read, update};
use crate::{
    platform::commands::{self, RunCommand},
    theme,
};

/// Whether the editor drawing `view` fills the screen.
pub fn is_on(cx: &App, view: EntityId) -> bool {
    read(cx, |wb, _| wb.full_screen == Some(view)).unwrap_or(false)
}

/// Fills the screen with the active editor, when it is the one drawing `view`.
pub fn enter(view: EntityId, window: &mut Window, cx: &mut App) {
    let entered = update(cx, |wb, cx| {
        let active = wb.active_editor().map(|e| e.instance.view.entity_id());
        if active != Some(view) || wb.full_screen == Some(view) {
            return false;
        }
        wb.full_screen = Some(view);
        cx.notify();
        true
    });
    if entered == Some(true) && !window.is_fullscreen() {
        window.toggle_fullscreen();
    }
}

pub fn leave(window: &mut Window, cx: &mut App) {
    let left = update(cx, |wb, cx| {
        cx.notify();
        wb.full_screen.take().is_some()
    });
    if left == Some(true) && window.is_fullscreen() {
        window.toggle_fullscreen();
    }
}

/// The workbench while an editor fills the screen; None when none does.
pub fn render(
    wb: &Workbench,
    window: &mut Window,
    cx: &mut Context<Workbench>,
) -> Option<AnyElement> {
    let wanted = wb.full_screen?;
    let view = wb
        .active_editor()
        .map(|e| e.instance.view.clone())
        .filter(|v| v.entity_id() == wanted);
    let Some(view) = view else {
        // Another editor came forward (a breakpoint opened Disassembly), or this one was closed.
        window.defer(cx, leave);
        return None;
    };
    Some(
        div()
            .id("workbench")
            .key_context("Workbench")
            .track_focus(&wb.focus)
            .on_action(cx.listener(|_, action: &RunCommand, window, cx| {
                commands::execute_with(action.id.clone(), action.arg.clone(), window, cx);
            }))
            // Before the view gets it; a quick input over it has the Escape to itself.
            .capture_key_down(cx.listener(|wb, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" && wb.quick_input.is_none() {
                    cx.stop_propagation();
                    window.defer(cx, leave);
                }
            }))
            .relative()
            .size_full()
            .bg(rgb(0x000000))
            .text_color(theme::foreground())
            .font_family(theme::UI_FONT)
            .text_size(px(13.))
            .child(div().size_full().child(view))
            .children(notifications::render(false, cx))
            .when_some(wb.quick_input.as_ref(), |d, q| {
                d.child(q.render(None, window, cx))
            })
            .into_any_element(),
    )
}
