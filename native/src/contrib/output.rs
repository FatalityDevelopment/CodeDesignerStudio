//! The Output panel (`web/src/contrib/output/outputView.tsx`): the active channel's lines in the editor font,
//! a channel picker, Clear Output, and Ctrl+Shift+U. It follows the newest line, as VS Code's output does, until
//! you scroll up or select in it; scrolling back to the end, clicking its last line, switching channel, showing it
//! again or coming back to the window makes it follow again. Its text is selected with the mouse (a double click
//! takes a word, a third the line, Shift extends) or Ctrl+A, and copied with Ctrl+C or its menu.

use std::{ops::Range, time::Duration};

use gpui_kit::{
    AnyElement, App, ClipboardItem, FocusHandle, Global, HighlightStyle, InteractiveElement,
    IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels,
    Point, ScrollStrategy, SharedString, Styled, StyledText, Task, TextRun,
    UniformListScrollHandle, Window, canvas,
    component::{
        input::{Copy, SelectAll},
        menu::{ContextMenuExt, PopupMenuItem},
    },
    div, font, px, uniform_list,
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

/// A line's height.
const LINE: f32 = 19.;
const TEXT: f32 = 14.;

/// How often a selection dragged past the view's edge scrolls by a line.
const DRAG_SCROLL: Duration = Duration::from_millis(40);

/// A place in a channel's text: its line, counted from the channel's beginning, and the byte in it.
type Place = (usize, usize);

/// What is selected: from where to where the mouse went, whichever comes first.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Selection {
    from: Place,
    to: Place,
}

impl Selection {
    fn ordered(&self) -> (Place, Place) {
        (self.from.min(self.to), self.from.max(self.to))
    }

    /// What is selected of a line this long; None when nothing is.
    fn on_line(&self, line: usize, len: usize) -> Option<Range<usize>> {
        let (start, end) = self.ordered();
        if line < start.0 || line > end.0 {
            return None;
        }
        let a = if line == start.0 { start.1.min(len) } else { 0 };
        let b = if line == end.0 { end.1.min(len) } else { len };
        (a < b).then_some(a..b)
    }

    /// The selected text of a channel whose first line kept is number `first`.
    fn text(&self, first: usize, lines: &[SharedString]) -> String {
        let (start, end) = self.ordered();
        let from = start.0.max(first);
        let shown = from.saturating_sub(first)..(end.0 + 1).saturating_sub(first).min(lines.len());
        let picked: Vec<&str> = lines
            .get(shown)
            .unwrap_or_default()
            .iter()
            .enumerate()
            .map(|(i, l)| self.on_line(from + i, l.len()).map_or("", |r| &l[r]))
            .collect();
        picked.join("\n")
    }
}

/// The word (or the run of spaces, or the mark) at a byte of a line; the word just before it, when it is at its end.
fn word_at(line: &str, at: usize) -> Range<usize> {
    let kind = |c: char| match c {
        c if c.is_alphanumeric() || c == '_' => 0,
        c if c.is_whitespace() => 1,
        _ => 2,
    };
    let mut at = line.floor_char_boundary(at.min(line.len()));
    let next = line[at..].chars().next();
    let before = line[..at].chars().next_back();
    if let Some(c) = before
        && (next.is_none() || (kind(c) == 0 && next.is_some_and(|n| kind(n) != 0)))
    {
        at -= c.len_utf8();
    }
    let Some(c) = line[at..].chars().next() else {
        return 0..0;
    };
    if kind(c) == 2 {
        return at..at + c.len_utf8();
    }
    let same = |x: &char| kind(*x) == kind(c);
    let len = |chars: &mut dyn Iterator<Item = char>| -> usize {
        chars.take_while(same).map(char::len_utf8).sum()
    };
    at - len(&mut line[..at].chars().rev())..at + len(&mut line[at..].chars())
}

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

/// Whether the view follows the last line, what it last showed, and what is selected in it.
struct Follow {
    handle: UniformListScrollHandle,
    follow: bool,
    channel: SharedString,
    window_active: bool,
    focus: FocusHandle,
    selection: Option<Selection>,
    /// The mouse selects: where it is.
    dragging: Option<Point<Pixels>>,
    /// Scrolls on while it is past an edge.
    _drag_scroll: Option<Task<()>>,
}

impl Global for Follow {}

fn follow(cx: &mut App) -> &mut Follow {
    if !cx.has_global::<Follow>() {
        let focus = cx.focus_handle();
        cx.set_global(Follow {
            handle: UniformListScrollHandle::new(),
            follow: true,
            channel: SharedString::default(),
            window_active: true,
            focus,
            selection: None,
            dragging: None,
            _drag_scroll: None,
        });
    }
    cx.global_mut::<Follow>()
}

/// Follows the last line again (the Output shown again).
pub fn scroll_to_end(cx: &mut App) {
    follow(cx).follow = true;
}

fn at_end(handle: &UniformListScrollHandle) -> bool {
    // The offset is negative: -max_offset at the end.
    let handle = &handle.0.borrow().base_handle;
    f32::from(handle.offset().y) <= -f32::from(handle.max_offset().y) + 2.
}

fn lines_of<'a>(cx: &'a App, channel: &str) -> (usize, &'a [SharedString]) {
    cx.try_global::<Channels>()
        .map(|c| c.lines(channel))
        .unwrap_or_default()
}

/// The place in the text at a point in the window: the nearest one, when it is beside the text.
fn place_at(at: Point<Pixels>, window: &Window, cx: &mut App) -> Option<Place> {
    let channel = active_channel(cx);
    let (bounds, offset) = {
        let list = follow(cx).handle.0.borrow();
        (list.base_handle.bounds(), list.base_handle.offset())
    };
    let (first, lines) = lines_of(cx, &channel);
    let y = f32::from(at.y - bounds.top() - offset.y);
    let row = ((y / LINE).max(0.) as usize).min(lines.len().checked_sub(1)?);
    if y < 0. {
        return Some((first, 0));
    }
    let line = lines[row].clone();
    if y >= lines.len() as f32 * LINE {
        return Some((first + row, line.len()));
    }
    let run = TextRun {
        len: line.len(),
        font: font(theme::MONO_FONT),
        color: theme::foreground().into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let x = at.x - bounds.left() - offset.x;
    let column = window
        .text_system()
        .shape_line(line, px(TEXT), &[run], None)
        .closest_index_for_x(x);
    Some((first + row, column))
}

fn press(e: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    let focus = follow(cx).focus.clone();
    focus.focus(window, cx);
    let Some(place) = place_at(e.position, window, cx) else {
        return scroll_to_end(cx);
    };
    let channel = active_channel(cx);
    let (first, lines) = lines_of(cx, &channel);
    let line = &lines[place.0 - first];
    let last = place.0 + 1 == first + lines.len();
    let (from, to) = match e.click_count {
        2 => {
            let word = word_at(line, place.1);
            (word.start, word.end)
        }
        3.. => (0, line.len()),
        _ => (place.1, place.1),
    };
    let f = follow(cx);
    // Lines that come in stay out of the way of selecting; a click on the last one goes on with them.
    f.follow = last;
    f.selection = Some(match f.selection {
        Some(s) if e.modifiers.shift => Selection { to: place, ..s },
        _ => Selection {
            from: (place.0, from),
            to: (place.0, to),
        },
    });
    // A word or a line stays as it was taken.
    f.dragging = (e.click_count == 1).then_some(e.position);
    window.refresh();
}

/// The mouse went on while selecting: the selection goes to it, and past the view's edge the view goes on too.
fn drag_to(at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    if let Some(place) = place_at(at, window, cx)
        && let Some(selection) = &mut follow(cx).selection
        && selection.to != place
    {
        selection.to = place;
        window.refresh();
    }
    let f = follow(cx);
    f.dragging = Some(at);
    if f.selection.is_some_and(|s| s.from != s.to) {
        f.follow = false;
    }
    let by = {
        let list = f.handle.0.borrow();
        let bounds = list.base_handle.bounds();
        if at.y < bounds.top() {
            LINE
        } else if at.y > bounds.bottom() {
            -LINE
        } else {
            0.
        }
    };
    if by == 0. {
        f._drag_scroll = None;
    } else if f._drag_scroll.is_none() {
        let scroll = window.spawn(cx, async move |cx| {
            loop {
                cx.background_executor().timer(DRAG_SCROLL).await;
                let more = cx.update(|window, cx| {
                    let f = follow(cx);
                    let handle = f.handle.0.borrow().base_handle.clone();
                    let mut offset = handle.offset();
                    offset.y = (offset.y + px(by)).clamp(-handle.max_offset().y, px(0.));
                    handle.set_offset(offset);
                    let Some(at) = f.dragging else {
                        return false;
                    };
                    if let Some(place) = place_at(at, window, cx)
                        && let Some(selection) = &mut follow(cx).selection
                    {
                        selection.to = place;
                    }
                    window.refresh();
                    true
                });
                if !more.unwrap_or(false) {
                    return;
                }
            }
        });
        follow(cx)._drag_scroll = Some(scroll);
    }
}

fn release(cx: &mut App) {
    let f = follow(cx);
    f.dragging = None;
    f._drag_scroll = None;
}

/// The selected text; None when nothing is.
fn selected(cx: &mut App) -> Option<String> {
    let selection = follow(cx).selection?;
    let channel = active_channel(cx);
    let (first, lines) = lines_of(cx, &channel);
    Some(selection.text(first, lines)).filter(|t| !t.is_empty())
}

fn copy(cx: &mut App) {
    if let Some(text) = selected(cx) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

fn select_all(window: &mut Window, cx: &mut App) {
    let channel = active_channel(cx);
    let (first, lines) = lines_of(cx, &channel);
    let Some(last) = lines.last() else {
        return;
    };
    let to = (first + lines.len() - 1, last.len());
    let f = follow(cx);
    f.selection = Some(Selection {
        from: (first, 0),
        to,
    });
    f.follow = false;
    window.refresh();
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let channel = active_channel(cx);
    let active = window.is_window_active();
    let f = follow(cx);
    let scrolled_back = !f.follow && f.dragging.is_none() && at_end(&f.handle);
    let selecting = f.selection.is_some_and(|s| s.from != s.to);
    if f.channel != channel {
        f.follow = true;
        f.selection = None;
        f.dragging = None;
    } else if !selecting && ((active && !f.window_active) || scrolled_back) {
        f.follow = true;
    }
    f.channel = channel.clone();
    f.window_active = active;
    let (handle, following, focus) = (f.handle.clone(), f.follow, f.focus.clone());
    let count = lines_of(cx, &channel).1.len();
    if following && count > 0 {
        handle.scroll_to_item(count - 1, ScrollStrategy::Bottom);
    }
    output::note_shown(cx);
    let marked = HighlightStyle {
        background_color: Some(theme::selection_bg().into()),
        ..Default::default()
    };
    // Only the lines in view are drawn.
    let rows = uniform_list("output-lines", count, move |range, _, cx| {
        let selection = follow(cx).selection;
        let (first, lines) = lines_of(cx, &channel);
        range
            .filter_map(|ix| Some((ix, lines.get(ix)?)))
            .map(|(ix, line)| {
                let marks = selection.and_then(|s| s.on_line(first + ix, line.len()));
                div().h(px(LINE)).whitespace_nowrap().child(
                    StyledText::new(line.clone()).with_highlights(marks.map(|r| (r, marked))),
                )
            })
            .collect::<Vec<_>>()
    })
    .track_scroll(&handle)
    .size_full();
    div()
        .id("output-text")
        // As the text views': Ctrl+C and Ctrl+A.
        .key_context("TextView")
        .track_focus(&focus)
        .size_full()
        .px(px(20.))
        .cursor_text()
        .on_scroll(|e, window, cx| {
            // Scrolling up leaves the end; scrolling back down to it follows again (seen at the next render).
            if f32::from(e.delta.pixel_delta(window.line_height()).y) > 0. {
                follow(cx).follow = false;
            }
        })
        .on_mouse_down(MouseButton::Left, press)
        .on_action(|_: &Copy, _, cx| copy(cx))
        .on_action(|_: &SelectAll, window, cx| select_all(window, cx))
        .font_family(theme::MONO_FONT)
        .text_size(px(TEXT))
        .line_height(px(LINE))
        .child(rows)
        // The mouse is followed outside the view too while it selects.
        .child(
            canvas(
                |_, _, _| {},
                |_, _, window, cx| {
                    if follow(cx).dragging.is_none() {
                        return;
                    }
                    window.on_mouse_event(|e: &MouseMoveEvent, phase, window, cx| {
                        if !phase.bubble() || follow(cx).dragging.is_none() {
                            return;
                        }
                        if e.pressed_button == Some(MouseButton::Left) {
                            drag_to(e.position, window, cx);
                        } else {
                            release(cx);
                        }
                    });
                    window.on_mouse_event(|_: &MouseUpEvent, phase, _, cx| {
                        if phase.bubble() {
                            release(cx);
                        }
                    });
                },
            )
            .absolute()
            .size_0(),
        )
        .context_menu(|menu, _, cx| {
            let some = selected(cx).is_some();
            menu.item(
                PopupMenuItem::new("Copy")
                    .disabled(!some)
                    .on_click(|_, _, cx| copy(cx)),
            )
            .item(PopupMenuItem::new("Select All").on_click(|_, window, cx| select_all(window, cx)))
            .separator()
            .item(
                PopupMenuItem::new("Clear Output").on_click(|_, window, cx| {
                    commands::execute("workbench.output.action.clearOutput", window, cx)
                }),
            )
        })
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
                    workbench::update(cx, |wb, cx| wb.show_panel_container("output", cx));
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

#[cfg(test)]
mod tests {
    use gpui_kit::{Context, Modifiers, Render, TestAppContext, VisualTestContext, point};

    use super::*;

    struct Panel;
    impl Render for Panel {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            super::render(window, cx)
        }
    }

    fn shown<'a>(lines: &[&str], cx: &'a mut TestAppContext) -> &'a mut VisualTestContext {
        cx.update(|cx| {
            gpui_kit::init(cx);
            for line in lines {
                output::append(cx, output::MAIN_CHANNEL, (*line).to_owned());
            }
        });
        let (_, cx) = cx.add_window_view(|window, cx| {
            use gpui_kit::AppContext;
            let panel = cx.new(|_| Panel);
            gpui_kit::base::Root::new(panel, window, cx)
        });
        cx.run_until_parked();
        cx
    }

    fn drag(from: (f32, f32), to: (f32, f32), cx: &mut VisualTestContext) {
        let at = |(x, line): (f32, f32)| point(px(x), px((line + 0.5) * LINE));
        let left = Some(MouseButton::Left);
        cx.simulate_mouse_down(at(from), MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        cx.simulate_mouse_move(at(to), left, Modifiers::default());
        cx.simulate_mouse_up(at(to), MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
    }

    fn copied(cx: &mut VisualTestContext) -> Option<String> {
        cx.simulate_keystrokes("ctrl-c");
        cx.read_from_clipboard().and_then(|c| c.text())
    }

    #[gpui_kit::test]
    fn copies_what_is_dragged_over(cx: &mut TestAppContext) {
        let cx = shown(&["first line", "second line", "third"], cx);
        assert_eq!(copied(cx), None);
        // From before the first line to past the end of the second.
        drag((2., 0.), (900., 1.), cx);
        assert_eq!(copied(cx).as_deref(), Some("first line\nsecond line"));
        // Upwards, and lines that come in meanwhile change nothing.
        drag((900., 2.), (2., 1.), cx);
        cx.update(|_, cx| output::append(cx, output::MAIN_CHANNEL, "fourth"));
        cx.run_until_parked();
        assert_eq!(copied(cx).as_deref(), Some("second line\nthird"));
        cx.simulate_keystrokes("ctrl-a");
        assert_eq!(
            copied(cx).as_deref(),
            Some("first line\nsecond line\nthird\nfourth")
        );
    }

    #[test]
    fn a_selection_stays_on_its_lines() {
        let lines: Vec<SharedString> = ["ab", "", "cde"].map(Into::into).into();
        let s = Selection {
            from: (12, 2),
            to: (10, 1),
        };
        assert_eq!(s.text(10, &lines), "b\n\ncd");
        // The first two lines are gone.
        assert_eq!(s.text(12, &lines[2..]), "cd");
        assert_eq!(s.text(13, &[]), "");
    }

    #[test]
    fn a_double_click_takes_a_word() {
        let word = |at| &"a1_b  (é)"[word_at("a1_b  (é)", at)];
        assert_eq!(
            [word(0), word(3), word(4), word(6), word(7), word(10)],
            ["a1_b", "a1_b", "a1_b", "(", "é", ")"]
        );
        assert_eq!(word_at("", 0), 0..0);
    }
}
