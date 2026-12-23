//! What the pages in the editor area are made of, so that they look alike: one header, one toolbar and its buttons,
//! section titles, side text, and what a page says when it has nothing to show.

// The pages take these up one by one.
#![allow(dead_code)]

use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
    prelude::FluentBuilder, px, relative,
};

use crate::{
    base::icons::{Glyph, icon},
    theme,
};

/// A page's own text sizes: its title, a section's title; the rest is the workbench's 13 px.
pub const TITLE: f32 = 20.;
pub const SECTION: f32 = 14.;

/// A page's title with a line on what it is for.
pub fn header(title: impl Into<SharedString>, about: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .text_size(px(TITLE))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(muted(about))
}

pub fn section_title(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .text_size(px(SECTION))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .child(text.into())
}

/// The row of tools across the top of a page.
pub fn toolbar() -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .border_b_1()
        .border_color(theme::widget_border())
}

/// A tool: an icon with an optional label; `active` for the page's main action, or one that is on.
pub fn tool(
    id: impl Into<SharedString>,
    glyph: Glyph,
    label: Option<String>,
    enabled: bool,
    active: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(gpui_kit::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(24.))
        .px(px(7.))
        .rounded(px(4.))
        .border_1()
        .border_color(if active {
            theme::focus_border()
        } else {
            theme::input_border()
        })
        .bg(if active {
            theme::button_bg()
        } else {
            theme::input_bg()
        })
        .when(active, |d| d.text_color(theme::button_fg()))
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::dropdown_border()))
        })
        .child(icon(glyph, px(14.)).when(active, |i| i.text_color(theme::button_fg())))
        .children(label)
}

/// Text that explains, beside what the page is about.
pub fn muted(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .text_color(theme::description_foreground())
        .child(text.into())
}

/// A page with nothing to show: what it would show, and what to press to get there.
pub fn empty(
    glyph: Glyph,
    text: impl Into<SharedString>,
    action: Option<AnyElement>,
) -> AnyElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(14.))
        .p(px(24.))
        .child(icon(glyph, px(40.)).text_color(theme::description_foreground()))
        .child(
            muted(text)
                .max_w(px(420.))
                .text_center()
                .line_height(relative(1.5)),
        )
        .children(action)
        .into_any_element()
}
