//! The chat's text: Claude's replies, what the user sent and what tools answered, all of it selected with the mouse
//! and copied with Ctrl+C, across messages too. A selection runs over text views in the order they are painted, so
//! plain and mono text are text views as well: one block of code each, drawn without a code block's box.
//!
//! A text is parsed and coloured once. The chat draws only the rows in sight, and a text view the window does not
//! draw loses its state, so the states are kept here, by the view that shows them, until it shows another chat.

use std::{
    borrow::Cow,
    cell::Cell,
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::{
    App, AppContext, BorrowAppContext, ElementId, Entity, EntityId, Global, InteractiveElement,
    IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point,
    RenderOnce, SharedString, StyleRefinement, Styled, ViewElement, Window,
    base::{
        TextSelection,
        text::{CaretAffinity, TextView, TextViewMotion, TextViewState, TextViewStyle},
    },
    div,
    prelude::FluentBuilder,
    px,
};

use super::{
    code::{self, As, Highlighter, Runs},
    fence_actions, links,
};
use crate::theme;

/// Addresses in a text, as links to the Disassembly.
type Links = Rc<Vec<(Range<usize>, u64)>>;

/// A text as it was last drawn in a view.
struct Kept {
    state: Entity<TextViewState>,
    /// What it was made from, to tell when it is another.
    source: String,
    how: How,
    /// How long the fence before a plain text is.
    fence: usize,
    links: Links,
    /// The mouse is on a link.
    on_link: Rc<Cell<bool>>,
    /// The colours it was given, and what hands them to the text view: a new one would colour the text again.
    runs: Option<(Runs, Highlighter)>,
}

#[derive(Default)]
struct Texts {
    kept: HashMap<(EntityId, SharedString), Kept>,
    /// Views with a text that was first measured before it was parsed.
    parsed: HashSet<EntityId>,
}
impl Global for Texts {}

/// Texts longer than this are parsed in the background, and are empty until then.
const PARSED_AT_ONCE: usize = 4 * 1024;

/// Whether a text a view shows was parsed since this was last asked: its row has another height now.
pub fn take_parsed(view: EntityId, cx: &mut App) -> bool {
    cx.has_global::<Texts>() && cx.global_mut::<Texts>().parsed.remove(&view)
}

/// Lets go of a view's texts: it shows another chat, or is gone.
pub fn forget(view: EntityId, cx: &mut App) {
    if cx.has_global::<Texts>() {
        cx.global_mut::<Texts>().kept.retain(|k, _| k.0 != view);
    }
}

#[derive(Clone, PartialEq)]
enum How {
    Markdown,
    /// As it is, in the style around it.
    Plain,
    Code(As),
}

/// A selectable text. Its id is its own in the view that shows it.
pub struct ChatText {
    id: SharedString,
    text: String,
    how: How,
    runs: Option<Runs>,
    live: bool,
}

/// How long the words Claude writes take to come up, and how far apart those that came together start.
const FADE: Duration = Duration::from_millis(280);
const FADE_APART: Duration = Duration::from_millis(22);

/// The longest word waited for (in bytes): writing without spaces is shown as it comes.
const LONGEST_WORD: usize = 48;

/// What to show of a text still being written: its whole words. One half there would change as its rest came: an
/// address is a link only once all its digits are, and marks only once they are closed.
pub fn whole_words(text: &str) -> &str {
    let end = text
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map_or(0, |(i, c)| i + c.len_utf8());
    if text.len() - end > LONGEST_WORD {
        text
    } else {
        &text[..end]
    }
}

/// Claude's markdown.
pub fn markdown(id: impl Into<SharedString>, text: &str) -> ChatText {
    ChatText::new(id, text, How::Markdown)
}

/// Text as it is, in the font and colour around it.
pub fn plain(id: impl Into<SharedString>, text: &str) -> ChatText {
    ChatText::new(id, text, How::Plain)
}

/// Code or a tool's answer, in its colours, its addresses links that open Disassembly there.
pub fn code(id: impl Into<SharedString>, text: &str, how: &As) -> ChatText {
    ChatText::new(id, text, How::Code(how.clone()))
}

impl ChatText {
    fn new(id: impl Into<SharedString>, text: &str, how: How) -> Self {
        Self {
            id: id.into(),
            text: text.to_owned(),
            how,
            runs: None,
            live: false,
        }
    }

    /// Still being written: what is added to it fades in, word by word.
    pub fn live(mut self, live: bool) -> Self {
        self.live = live;
        self
    }

    /// Coloured as told.
    pub fn runs(mut self, runs: Runs) -> Self {
        self.runs = Some(runs);
        self
    }
}

/// A text as one block of code, and where in that the text starts.
fn fenced(lang: &str, text: &str) -> (String, usize) {
    let longest = text
        .split(|c| c != '`')
        .map(str::len)
        .max()
        .unwrap_or_default();
    let fence = "`".repeat(longest.max(2) + 1);
    let open = format!("{fence}{lang}\n");
    (format!("{open}{text}\n{fence}"), open.len())
}

/// Line ends as a block of code has them, so a place in the text is the same place in the block.
fn one_kind_of_line_end(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// The text view's text, how long the fence before it is, and its links.
fn source(text: &str, how: &How) -> (String, usize, Links) {
    let lang = match how {
        How::Markdown => {
            return (
                links::with_addresses(text).into_owned(),
                0,
                Links::default(),
            );
        }
        How::Plain => code::PLAIN.to_owned(),
        How::Code(how) => code::fence_language(how),
    };
    let text = one_kind_of_line_end(text);
    let links = match how {
        How::Code(As::Output) => code::links(&text),
        _ => Vec::new(),
    };
    let (block, fence) = fenced(&lang, &text);
    (block, fence, Rc::new(links))
}

/// The link at a place in the window.
fn link_at(
    state: &Entity<TextViewState>,
    fence: usize,
    links: &[(Range<usize>, u64)],
    at: Point<Pixels>,
    cx: &App,
) -> Option<u64> {
    let state = state.read(cx);
    let offset = state
        .source_offset_for_point(at)?
        .offset()
        .checked_sub(fence)?;
    let (range, address) = links
        .iter()
        .find(|(r, _)| r.start <= offset && offset <= r.end)?;
    // The offset is the nearest one: beside the line's end is not on its last word.
    let edge = |offset: usize, side| state.bounds_for_source_offset(fence + offset, side);
    if let Some(a) = edge(range.start, CaretAffinity::Downstream)
        && let Some(b) = edge(range.end, CaretAffinity::Upstream)
        && a.top() == b.top()
        && !(a.left() <= at.x && at.x <= b.left())
    {
        return None;
    }
    Some(*address)
}

impl IntoElement for ChatText {
    type Element = ViewElement<Self>;

    fn into_element(self) -> Self::Element {
        ViewElement::new(self)
    }
}

impl RenderOnce for ChatText {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = (window.current_view(), self.id.clone());
        let known = cx.default_global::<Texts>().kept.get(&key);
        if !known.is_some_and(|k| k.source == self.text && k.how == self.how) {
            let state = known.map(|k| k.state.clone());
            let (text, fence, links) = source(&self.text, &self.how);
            let clickable = !links.is_empty();
            let state = match state {
                Some(state) => {
                    state.update(cx, |s, cx| {
                        if self.live {
                            s.set_motion(
                                TextViewMotion::default()
                                    .with_stream_fade(FADE)
                                    .with_stream_fade_stagger(FADE_APART),
                            );
                        }
                        s.set_text(&text, cx)
                    });
                    state
                }
                None => {
                    let state = cx.new(|cx| TextViewState::markdown(&text, cx));
                    if text.len() > PARSED_AT_ONCE {
                        let view = key.0;
                        let mut told = false;
                        cx.observe(&state, move |state, cx| {
                            if !told && !state.read(cx).rendered_text().is_empty() {
                                told = true;
                                cx.global_mut::<Texts>().parsed.insert(view);
                                cx.notify(view);
                            }
                        })
                        .detach();
                    }
                    state
                }
            };
            state.update(cx, |s, cx| s.set_hit_testable(clickable, cx));
            cx.global_mut::<Texts>().kept.insert(
                key.clone(),
                Kept {
                    state,
                    source: self.text,
                    how: self.how.clone(),
                    fence,
                    links,
                    on_link: Rc::default(),
                    runs: None,
                },
            );
        }
        let shared = code::highlighter(cx);
        let (state, fence, links, on_link, highlighter) =
            cx.update_global::<Texts, _>(|texts, _| {
                let kept = texts.kept.get_mut(&key).expect("kept above");
                let highlighter = match self.runs {
                    None => shared,
                    Some(runs) => match &kept.runs {
                        Some((r, h)) if *r == runs => h.clone(),
                        _ => {
                            let given = runs.clone();
                            let h: Highlighter = Arc::new(move |_| given.clone());
                            kept.runs = Some((runs, h.clone()));
                            h
                        }
                    },
                };
                (
                    kept.state.clone(),
                    kept.fence,
                    kept.links.clone(),
                    kept.on_link.clone(),
                    highlighter,
                )
            });
        let style = TextViewStyle::from_theme(&gpui_kit::base::Theme::global(cx))
            .with_link(theme::text_link().into());
        let view = TextView::new(&state)
            .selectable(true)
            .shared_code_block_highlighter(highlighter);
        if self.how == How::Markdown {
            return view
                .style(
                    style.with_code_block(
                        StyleRefinement::default()
                            .pt(px(32.))
                            .pb(px(10.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .text_size(px(12.)),
                    ),
                )
                .code_block_actions(|block, _, _| {
                    fence_actions(&block.lang().unwrap_or_default(), &block.code())
                })
                .on_link_click(|url, _, window, cx| {
                    let folder = super::session(cx)
                        .read(cx)
                        .folder
                        .clone()
                        .or_else(|| crate::contrib::files::folder(cx));
                    links::open(url, folder, window, cx)
                })
                .into_any_element();
        }
        // The style around it, over that of a block of code.
        let around = window.text_style();
        let mut block = StyleRefinement::default()
            .p_0()
            .border_0()
            .bg(gpui_kit::transparent_black())
            .font_family(around.font_family.clone())
            .line_height(around.line_height);
        block.text.font_size = Some(around.font_size);
        let view = view
            .style(style.with_foreground(around.color).with_code_block(block))
            // Without any, a block shows its language in its corner.
            .code_block_actions(|_, _, _| gpui_kit::Empty);
        if links.is_empty() {
            return view.into_any_element();
        }
        let (moved_state, moved_links, over) = (state.clone(), links.clone(), on_link.clone());
        div()
            .id(ElementId::Name(format!("links-{}", self.id).into()))
            .on_mouse_move(move |e: &MouseMoveEvent, window, cx| {
                let on = e.pressed_button.is_none()
                    && link_at(&moved_state, fence, &moved_links, e.position, cx).is_some();
                if over.replace(on) != on {
                    window.refresh();
                }
            })
            .on_mouse_up(MouseButton::Left, move |e: &MouseUpEvent, window, cx| {
                // A drag over it selects.
                if !TextSelection::has_selection(window, cx)
                    && let Some(address) = link_at(&state, fence, &links, e.position, cx)
                {
                    links::show_code(address, window, cx);
                }
            })
            .child(view.when(on_link.get(), |v| v.cursor_pointer()))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_with_fences_stays_one_block() {
        assert_eq!(fenced("x", "a"), ("```x\na\n```".to_owned(), 5));
        let (block, at) = fenced("x", "```c\nb\n```");
        assert_eq!(block, "````x\n```c\nb\n```\n````");
        assert!(block[at..].starts_with("```c"));
    }

    #[test]
    fn a_text_being_written_grows_by_whole_words() {
        assert_eq!(whole_words("at 0x0012"), "at ");
        assert_eq!(whole_words("at 0x00123450 "), "at 0x00123450 ");
        assert_eq!(whole_words("one\ntw"), "one\n");
        assert_eq!(whole_words("on"), "");
        let long = "漢".repeat(20);
        assert_eq!(whole_words(&long), long);
    }

    #[test]
    fn links_are_where_their_address_is_drawn() {
        let (block, fence, links) = source("a\r\n0x00123450 b", &How::Code(As::Output));
        let (range, address) = &links[0];
        assert_eq!(*address, 0x0012_3450);
        assert_eq!(&block[fence + range.start..fence + range.end], "0x00123450");
    }
}
