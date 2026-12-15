//! The Output panel (`web/src/contrib/output/outputView.tsx`): the active channel's lines in the editor font,
//! a channel picker, Clear Output, and Ctrl+Shift+U. It follows the newest line, as VS Code's output does, until
//! you scroll up; scrolling back to the end, clicking in it, switching channel, showing it again or coming back to
//! the window makes it follow again.

use gpui_kit::{
    AnyElement, App, Global, InteractiveElement, IntoElement, MouseButton, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::{
    base::icons,
    platform::{
        commands::{self, Command},
        contributions::{self, Location, View, ViewContainer},
        keybindings,
        output::{self, Channels},
    },
    theme, workbench,
};

fn active_channel(cx: &App) -> SharedString {
    // A saved channel that is gone (the main channel's old name) falls back to the main one.
    crate::base::storage::get_string("output.channel")
        .filter(|name| {
            cx.try_global::<Channels>()
                .is_some_and(|c| c.channels.iter().any(|(n, _)| n == name))
        })
        .map(Into::into)
        .unwrap_or_else(|| output::MAIN_CHANNEL.into())
}

/// Whether the view follows the last line, and what it last showed.
struct Follow {
    handle: ScrollHandle,
    follow: bool,
    channel: SharedString,
    window_active: bool,
}

impl Global for Follow {}

fn follow(cx: &mut App) -> &mut Follow {
    if !cx.has_global::<Follow>() {
        cx.set_global(Follow {
            handle: ScrollHandle::new(),
            follow: true,
            channel: SharedString::default(),
            window_active: true,
        });
    }
    cx.global_mut::<Follow>()
}

/// Follows the last line again (the Output shown again).
pub fn scroll_to_end(cx: &mut App) {
    follow(cx).follow = true;
}

fn at_end(handle: &ScrollHandle) -> bool {
    // The offset is negative: -max_offset at the end.
    f32::from(handle.offset().y) <= -f32::from(handle.max_offset().y) + 2.
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let channel = active_channel(cx);
    let active = window.is_window_active();
    let f = follow(cx);
    if f.channel != channel || (active && !f.window_active) || (!f.follow && at_end(&f.handle)) {
        f.follow = true;
    }
    f.channel = channel.clone();
    f.window_active = active;
    if f.follow {
        f.handle.scroll_to_bottom();
    }
    let handle = f.handle.clone();
    let lines: Vec<SharedString> = cx
        .try_global::<Channels>()
        .and_then(|c| {
            c.channels
                .iter()
                .find(|(n, _)| *n == channel)
                .map(|(_, l)| l.clone())
        })
        .unwrap_or_default();
    div()
        .id("output-text")
        .size_full()
        .px(px(20.))
        .overflow_y_scroll()
        .track_scroll(&handle)
        .on_scroll(|e, window, cx| {
            // Scrolling up leaves the end; scrolling back down to it follows again (seen at the next render).
            if f32::from(e.delta.pixel_delta(window.line_height()).y) > 0. {
                follow(cx).follow = false;
            }
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| scroll_to_end(cx))
        .font_family(theme::MONO_FONT)
        .text_size(px(14.))
        .line_height(px(19.))
        .children(
            lines
                .into_iter()
                .map(|line| div().whitespace_nowrap().child(line)),
        )
        .into_any_element()
}

/// The channel picker: a dropdown under its button listing the channels, the active one checked (VS Code's
/// select box in the Output title).
fn channel_picker(cx: &mut App) -> AnyElement {
    use gpui_kit::component::{
        Sizable,
        button::Button,
        menu::{DropdownMenu, PopupMenuItem},
    };
    let active = active_channel(cx);
    div()
        .mr(px(4.))
        .child(
            Button::new("output-channel")
                .label(active)
                .dropdown_caret(true)
                .outline()
                .xsmall()
                .bg(theme::dropdown_bg())
                .border_color(theme::dropdown_border())
                .rounded(px(2.))
                .dropdown_menu(|mut menu, _, cx| {
                    let active = active_channel(cx);
                    let names: Vec<SharedString> = cx
                        .try_global::<Channels>()
                        .map(|c| c.channels.iter().map(|(n, _)| n.clone()).collect())
                        .unwrap_or_default();
                    for name in names {
                        let checked = name == active;
                        menu =
                            menu.item(PopupMenuItem::new(name.clone()).checked(checked).on_click(
                                move |_, _, cx| {
                                    crate::base::storage::set("output.channel", name.to_string());
                                    cx.refresh_windows();
                                },
                            ));
                    }
                    menu
                }),
        )
        .into_any_element()
}

pub fn activate(cx: &mut App) {
    contributions::register_view_container(
        cx,
        ViewContainer {
            id: "output",
            title: "Output",
            icon: icons::OUTPUT,
            location: Location::Panel,
            order: 10,
        },
    );
    contributions::register_view(
        cx,
        View::new("workbench.panel.output", "output", "Output", render)
            .title_controls(|_, cx| channel_picker(cx))
            .action(
                "workbench.output.action.clearOutput",
                icons::CLEAR_ALL,
                "Clear Output",
            ),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.output.action.clearOutput",
            "Clear Output",
            |_, cx| {
                let channel = active_channel(cx);
                output::clear(cx, &channel);
            },
        )
        .category("View"),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.output.toggleOutput",
            "Toggle Output",
            |_, cx| {
                workbench::update(cx, |wb, cx| {
                    if wb.panel_visible && wb.panel_container == "output" {
                        wb.panel_visible = false;
                        wb.save_layout();
                        cx.notify();
                    } else {
                        wb.show_panel_container("output", cx);
                    }
                    scroll_to_end(cx);
                });
            },
        )
        .category("View"),
    );
    commands::register(
        cx,
        Command::with_arg(
            "workbench.action.output.selectChannel",
            "Select Output Channel",
            |arg, window, cx| match arg {
                Some(name) => {
                    scroll_to_end(cx);
                    crate::base::storage::set("output.channel", name.to_string());
                    cx.refresh_windows();
                }
                None => {
                    use crate::{
                        platform::commands::RunCommand,
                        workbench::quick_input::{self, QuickPickItem},
                    };
                    let names: Vec<SharedString> = cx
                        .try_global::<Channels>()
                        .map(|c| c.channels.iter().map(|(n, _)| n.clone()).collect())
                        .unwrap_or_default();
                    let items = names
                        .into_iter()
                        .map(|n| QuickPickItem {
                            label: n.clone(),
                            keys: None,
                            keywords: vec![],
                            run: RunCommand::with_arg("workbench.action.output.selectChannel", n),
                        })
                        .collect();
                    quick_input::show("Select an output channel", items, window, cx);
                }
            },
        )
        .category("Output")
        .hidden(),
    );
    keybindings::register(cx, "ctrl+shift+u", "workbench.action.output.toggleOutput");
}
