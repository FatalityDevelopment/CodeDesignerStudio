//! The debug toolbar, as VS Code's (`debug.toolBarLocation`): while an emulator is running, Continue/Pause, Step
//! Over, Step Into, Step Out, Reset and Stop are at hand whatever view is open. Docked, it has a row of its own
//! above the editors; floating, it sits over the top of them, where its gripper drags it sideways, off the tabs it
//! covers, and where it was left is kept.

use gpui_kit::{
    AnyElement, App, AppContext, Context, Empty, Global, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, Rgba, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgb,
};

use super::target::{self, State};
use crate::{
    base::{
        icons::{self, Glyph, icon16},
        storage,
    },
    platform::{commands, configuration},
    theme,
    workbench::parts,
};

pub const LOCATION: &str = "debug.toolBarLocation";
const OFFSET_KEY: &str = "debugToolbar.offset";

/// How far the toolbar was dragged from the centre (px), and where a drag started.
struct Position {
    offset: f32,
    grab: Option<(f32, f32)>,
    unsaved: bool,
}

impl Global for Position {}

/// What a gripper drag carries.
struct Dragging;

/// A drag shows nothing under the pointer: the toolbar itself moves.
struct NoPreview;

impl Render for NoPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

fn position(cx: &mut App) -> &mut Position {
    if !cx.has_global::<Position>() {
        cx.set_global(Position {
            offset: storage::get_f32(OFFSET_KEY, 0.),
            grab: None,
            unsaved: false,
        });
    }
    cx.global_mut::<Position>()
}

fn gripper() -> AnyElement {
    div()
        .id("debug-toolbar-gripper")
        .h(px(22.))
        .w(px(14.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .cursor_grab()
        .child(icon16(icons::GRIPPER).text_color(theme::description_foreground()))
        .on_mouse_down(MouseButton::Left, |e, _, cx| {
            let p = position(cx);
            p.grab = Some((f32::from(e.position.x), p.offset));
        })
        .on_drag(Dragging, |_, _, _, cx| cx.new(|_| NoPreview))
        .into_any_element()
}

/// `--vscode-debugIcon-*Foreground` (Dark Modern).
const BLUE: u32 = 0x75beff;
const GREEN: u32 = 0x89d185;
const RED: u32 = 0xf48771;

fn button(
    id: &'static str,
    glyph: Glyph,
    color: u32,
    title: &'static str,
    command: &'static str,
    enabled: bool,
) -> AnyElement {
    let color: Rgba = rgb(color);
    div()
        .id(id)
        .size(px(22.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .when(enabled, |d| d.hover(|s| s.bg(theme::toolbar_hover())))
        .when(!enabled, |d| d.opacity(0.4))
        .child(icon16(glyph).text_color(color))
        .tooltip(parts::command_tooltip(title, command))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            if enabled {
                commands::execute(command, window, cx)
            }
        })
        .into_any_element()
}

/// Whether the toolbar is on screen, docked or floating: other views then leave the run controls to it.
pub fn shown(cx: &App) -> bool {
    on_screen(
        &configuration::get_string(cx, LOCATION),
        target::console(cx).map(|c| c.state),
    )
}

fn on_screen(location: &str, state: Option<State>) -> bool {
    matches!(location, "docked" | "floating")
        && matches!(state, Some(State::Connected | State::Launching))
}

/// The toolbar's buttons, while there is an emulator to control.
fn buttons(cx: &App) -> Option<Vec<AnyElement>> {
    if !shown(cx) {
        return None;
    }
    let c = target::console(cx)?;
    let paused = c.paused.is_some();
    let launched = c.launched;
    let ready = c.state == State::Connected && c.description.is_some();
    Some(vec![
        if paused {
            button(
                "debug-continue",
                icons::DEBUG_CONTINUE,
                BLUE,
                "Continue",
                "console.resume",
                true,
            )
        } else {
            button(
                "debug-pause",
                icons::DEBUG_PAUSE,
                BLUE,
                "Pause",
                "console.pause",
                ready,
            )
        },
        button(
            "debug-step-over",
            icons::DEBUG_STEP_OVER,
            BLUE,
            "Step Over: one instruction, running over calls",
            "console.stepOver",
            paused,
        ),
        button(
            "debug-step-into",
            icons::DEBUG_STEP_INTO,
            BLUE,
            "Step: run one instruction",
            "console.stepInto",
            paused,
        ),
        button(
            "debug-step-out",
            icons::DEBUG_STEP_OUT,
            BLUE,
            "Step Out",
            "console.stepOut",
            paused,
        ),
        button(
            "debug-reset",
            icons::DEBUG_RESTART,
            GREEN,
            "Reset the Console",
            "console.reset",
            ready,
        ),
        button(
            "debug-controller",
            icons::GAME,
            BLUE,
            "Controller",
            "console.controller",
            ready,
        ),
        if launched {
            button(
                "debug-stop",
                icons::DEBUG_STOP,
                RED,
                "Stop",
                "console.stop",
                true,
            )
        } else {
            button(
                "debug-disconnect",
                icons::DEBUG_DISCONNECT,
                RED,
                "Disconnect",
                "console.stop",
                true,
            )
        },
    ])
}

/// Docked: a row of its own above the editors.
pub fn render_docked(_: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if configuration::get_string(cx, LOCATION) != "docked" {
        return None;
    }
    let buttons = buttons(cx)?;
    Some(
        div()
            .id("debug-toolbar")
            .flex_none()
            .h(px(30.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.))
            .bg(theme::title_bar_bg())
            .border_b_1()
            .border_color(theme::widget_border())
            .children(buttons)
            .into_any_element(),
    )
}

pub fn render_floating(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if configuration::get_string(cx, LOCATION) != "floating" {
        return None;
    }
    let buttons = buttons(cx)?;
    // A drag that has ended: keep where it was left.
    let dragging = cx.has_active_drag();
    let p = position(cx);
    if p.unsaved && !dragging {
        p.unsaved = false;
        p.grab = None;
        storage::set(OFFSET_KEY, f64::from(p.offset));
    }
    // Kept on screen when the window has shrunk since (the toolbar is about 210 px wide).
    let room = ((f32::from(window.viewport_size().width) - 210.) / 2.).max(0.);
    let offset = position(cx).offset.clamp(-room, room);
    Some(
        div()
            .id("debug-toolbar")
            .occlude()
            .relative()
            .left(px(offset))
            .on_drag_move::<Dragging>(|e, window, cx| {
                let width = f32::from(window.viewport_size().width);
                let own = f32::from(e.bounds.size.width);
                let x = f32::from(e.event.position.x);
                let p = position(cx);
                let Some((start, from)) = p.grab else { return };
                let room = ((width - own) / 2.).max(0.);
                p.offset = (from + x - start).clamp(-room, room);
                p.unsaved = true;
                cx.refresh_windows();
            })
            .mt(px(2.))
            .h(px(28.))
            .px(px(4.))
            .flex()
            .items_center()
            .gap(px(2.))
            .rounded(px(5.))
            .bg(theme::debug_toolbar_bg())
            .border_1()
            .border_color(theme::widget_border())
            .shadow_lg()
            .child(gripper())
            .children(buttons)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_on_screen_only_with_an_emulator_and_a_place() {
        for location in ["docked", "floating"] {
            assert!(on_screen(location, Some(State::Connected)));
            assert!(on_screen(location, Some(State::Launching)));
            assert!(!on_screen(location, Some(State::Exited)));
            assert!(!on_screen(location, None));
        }
        assert!(!on_screen("hidden", Some(State::Connected)));
    }
}
