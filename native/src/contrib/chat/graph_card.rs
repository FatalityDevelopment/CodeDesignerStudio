//! The call graph card: what a function calls as a tree to click through. A name opens the Disassembly there, an arrow
//! opens or folds what it calls (read from the running game when the tool stopped above it), and Callers goes the
//! other way.

use std::{cell::RefCell, collections::HashMap};

use gpui_kit::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use serde_json::json;

use super::{colour, icon, links, mono_box, muted, small_action};
use crate::{
    base::icons,
    platform::ai_tools::{self, parse_hex},
    theme,
};

/// Rows shown at most.
const MOST: usize = 300;
/// A tree of more rows than this starts with only its first level open.
const SMALL: usize = 14;

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub address: u64,
    pub name: String,
    pub calls: Calls,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Calls {
    Known(Vec<Node>),
    /// The tool did not go this deep.
    Unread,
    /// Shown above already.
    Above,
}

/// The tree in a `code_callgraph` answer that went `depth` levels down.
pub fn parse(text: &str, depth: usize) -> Option<Node> {
    let mut rows = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let level = (line.len() - line.trim_start().len()) / 2;
        let (address, name) = line.trim().split_once(' ')?;
        let address = parse_hex(address)?;
        let (name, above) = match name.strip_suffix(" (above)") {
            Some(name) => (name, true),
            None => (name, false),
        };
        let calls = match above {
            true => Calls::Above,
            false if level >= depth => Calls::Unread,
            false => Calls::Known(Vec::new()),
        };
        rows.push((
            level,
            Node {
                address,
                name: name.to_owned(),
                calls,
            },
        ));
    }
    let mut rows = rows.into_iter().peekable();
    let (0, root) = rows.next()? else {
        return None;
    };
    let root = grow(root, 0, &mut rows);
    rows.peek().is_none().then_some(root)
}

fn grow(
    mut node: Node,
    level: usize,
    rows: &mut std::iter::Peekable<std::vec::IntoIter<(usize, Node)>>,
) -> Node {
    while let Some((_, child)) = rows.next_if(|(l, _)| *l == level + 1) {
        let child = grow(child, level + 1, rows);
        if let Calls::Known(list) = &mut node.calls {
            list.push(child);
        }
    }
    node
}

fn count(node: &Node) -> usize {
    match &node.calls {
        Calls::Known(list) => 1 + list.iter().map(count).sum::<usize>(),
        _ => 1,
    }
}

/// The functions in a `code_callers` answer, each once, with where in it the first call is.
fn callers(text: &str) -> Vec<(u64, String)> {
    let mut out: Vec<(u64, String)> = Vec::new();
    for line in text.lines().filter(|l| l.starts_with("  ")) {
        let Some(at) = line.split_whitespace().next().and_then(parse_hex) else {
            continue;
        };
        let name = match line.rsplit_once(" in ") {
            Some((_, name)) => name.split('+').next().unwrap_or(name).to_owned(),
            None => format!("{at:08X}"),
        };
        if !out.iter().any(|(_, n)| *n == name) {
            out.push((at, name));
        }
    }
    out
}

#[derive(Clone)]
enum Read<T> {
    Reading,
    Done(T),
    Failed(String),
}

/// What the user opened and folded, and what was read for it: by card and place in its tree.
#[derive(Default)]
struct State {
    turned: HashMap<String, bool>,
    calls: HashMap<String, Read<Vec<Node>>>,
    callers: HashMap<String, Read<Vec<(u64, String)>>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn run(
    tool: &str,
    args: serde_json::Value,
    cx: &mut App,
    then: impl FnOnce(Result<String, String>) + 'static,
) {
    let Some(tool) = ai_tools::find(cx, tool) else {
        return;
    };
    (tool.run)(
        args,
        cx,
        Box::new(|r, cx| {
            then(r.map(|a| a.text));
            cx.refresh_windows();
        }),
    );
}

fn read_calls(key: String, address: u64, cpu: Option<String>, cx: &mut App) {
    STATE.with_borrow_mut(|s| s.calls.insert(key.clone(), Read::Reading));
    let args = json!({ "address": format!("{address:X}"), "depth": 1, "cpu": cpu });
    run("code_callgraph", args, cx, move |r| {
        let read = match r.map(|t| parse(&t, 1).map(|n| n.calls)) {
            Ok(Some(Calls::Known(list))) => Read::Done(list),
            Ok(_) => Read::Failed("Could not be read.".into()),
            Err(e) => Read::Failed(e),
        };
        STATE.with_borrow_mut(|s| s.calls.insert(key, read));
    });
}

struct Row {
    depth: usize,
    key: String,
    address: u64,
    name: String,
    /// Open or folded; None when it calls nothing (or is above).
    open: Option<bool>,
    unread: bool,
    note: String,
}

fn rows(node: &Node, key: String, depth: usize, open_to: usize, state: &State, out: &mut Vec<Row>) {
    let read = state.calls.get(&key);
    let (calls, note): (&[Node], String) = match (&node.calls, read) {
        (Calls::Known(list), _) => (list, String::new()),
        (Calls::Above, _) => (&[], "above".into()),
        (Calls::Unread, Some(Read::Done(list))) => (
            list,
            if list.is_empty() {
                "calls nothing".into()
            } else {
                String::new()
            },
        ),
        (Calls::Unread, Some(Read::Reading)) => (&[], "reading\u{2026}".into()),
        (Calls::Unread, Some(Read::Failed(e))) => (&[], e.clone()),
        (Calls::Unread, None) => (&[], String::new()),
    };
    let unread = node.calls == Calls::Unread && matches!(read, None | Some(Read::Failed(_)));
    let open = state.turned.get(&key).copied().unwrap_or(depth < open_to);
    out.push(Row {
        depth,
        address: node.address,
        name: node.name.clone(),
        open: if unread {
            Some(false)
        } else {
            (!calls.is_empty()).then_some(open)
        },
        unread,
        note,
        key: key.clone(),
    });
    if open {
        for (i, call) in calls.iter().enumerate() {
            rows(call, format!("{key}.{i}"), depth + 1, open_to, state, out);
        }
    }
}

fn place(id: String, address: u64, name: &str) -> impl IntoElement {
    div()
        .id(SharedString::from(id))
        .flex()
        .gap(px(8.))
        .cursor_pointer()
        .hover(|s| s.underline())
        .child(
            div()
                .text_color(colour::address())
                .child(format!("{address:08X}")),
        )
        .child(div().text_color(colour::label()).child(name.to_owned()))
        .on_click(move |_, window, cx| links::show_code(address, window, cx))
}

/// The card's button that shows who calls the function.
pub(super) fn callers_button(id: &str, root: u64, cpu: Option<String>) -> AnyElement {
    let key = id.to_owned();
    small_action(
        format!("card-callers-{id}"),
        "Callers",
        "Show who calls this function",
        move |_, cx| {
            // Pressed again, it hides them.
            if STATE.with_borrow_mut(|s| s.callers.remove(&key).is_some()) {
                return cx.refresh_windows();
            }
            STATE.with_borrow_mut(|s| s.callers.insert(key.clone(), Read::Reading));
            let key = key.clone();
            let args = json!({ "address": format!("{root:X}"), "cpu": cpu });
            run("code_callers", args, cx, move |r| {
                let read = match r {
                    Ok(text) => Read::Done(callers(&text)),
                    Err(e) => Read::Failed(e),
                };
                STATE.with_borrow_mut(|s| s.callers.insert(key, read));
            });
            cx.refresh_windows();
        },
    )
    .into_any_element()
}

pub(super) fn body(id: &str, root: &Node, cpu: &Option<String>) -> impl IntoElement {
    let mut list = Vec::new();
    let open_to = if count(root) > SMALL { 1 } else { usize::MAX };
    let called = STATE.with_borrow(|s| {
        rows(root, id.to_owned(), 0, open_to, s, &mut list);
        s.callers.get(id).cloned()
    });
    let more = list.len().saturating_sub(MOST);
    let above = called.map(|c| {
        let line = |text: String| div().text_color(muted()).child(text).into_any_element();
        let lines: Vec<AnyElement> = match c {
            Read::Reading => vec![line("Looking for callers\u{2026}".into())],
            Read::Failed(e) => vec![line(e)],
            Read::Done(l) if l.is_empty() => vec![line("Nothing calls it directly.".into())],
            Read::Done(l) => std::iter::once(line("Called by".into()))
                .chain(l.iter().enumerate().map(|(i, (at, name))| {
                    div()
                        .flex()
                        .pl(px(16.))
                        .child(place(format!("caller-{id}-{i}"), *at, name))
                        .into_any_element()
                }))
                .collect(),
        };
        div().pb(px(6.)).children(lines)
    });
    let row = |r: Row| {
        let (key, cpu, address, unread) = (r.key.clone(), cpu.clone(), r.address, r.unread);
        let open = r.open;
        let arrow = div()
            .id(SharedString::from(format!("graph-turn-{}", r.key)))
            .flex_none()
            .w(px(16.))
            .children(open.map(|open| {
                let glyph = if open {
                    icons::CHEVRON_DOWN
                } else {
                    icons::CHEVRON_RIGHT
                };
                icon(glyph, px(14.)).text_color(muted())
            }));
        div()
            .flex()
            .items_center()
            .whitespace_nowrap()
            .pl(px(14. * r.depth as f32))
            .child(match open {
                None => arrow.into_any_element(),
                Some(open) => arrow
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::list_hover()))
                    .on_click(move |_, _, cx| {
                        STATE.with_borrow_mut(|s| s.turned.insert(key.clone(), !open));
                        if unread {
                            read_calls(key.clone(), address, cpu.clone(), cx);
                        }
                        cx.refresh_windows();
                    })
                    .into_any_element(),
            })
            .child(place(format!("graph-go-{}", r.key), r.address, &r.name))
            .child(div().pl(px(8.)).text_color(muted()).child(r.note))
    };
    div()
        .id(SharedString::from(format!("graph-{id}")))
        .max_h(px(280.))
        .overflow_scroll()
        .child(
            mono_box()
                .rounded(px(0.))
                .children(above)
                .children(list.into_iter().take(MOST).map(row))
                .children((more > 0).then(|| {
                    div()
                        .text_color(muted())
                        .child(format!("\u{2026} {more} more"))
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "00100000 main\n  00100100 Init\n    00100200 Alloc\n  00100200 Alloc (above)\n  00100300 sub_00100300\n";

    #[test]
    fn reads_the_tree_and_what_it_did_not_follow() {
        let root = parse(TEXT, 2).unwrap();
        assert_eq!((root.address, count(&root)), (0x100000, 5));
        let Calls::Known(list) = &root.calls else {
            panic!()
        };
        assert_eq!(list.len(), 3);
        let Calls::Known(init) = &list[0].calls else {
            panic!()
        };
        assert_eq!(init[0].calls, Calls::Unread);
        assert_eq!(
            (&list[1].calls, list[1].name.as_str()),
            (&Calls::Above, "Alloc")
        );
        assert_eq!(list[2].calls, Calls::Known(Vec::new()));
        assert_eq!(parse("No game is running.", 2), None);
    }

    #[test]
    fn opens_what_was_read_since() {
        let root = parse(TEXT, 2).unwrap();
        let mut state = State::default();
        let shown = |state: &State, open_to| {
            let mut out = Vec::new();
            rows(&root, "c".into(), 0, open_to, state, &mut out);
            out.iter().map(|r| r.name.clone()).collect::<Vec<_>>()
        };
        assert_eq!(shown(&state, 9).len(), 5);
        // Only the first level is open in a large one.
        assert_eq!(shown(&state, 1).len(), 4);
        let read = parse("00100200 Alloc\n  00100900 memset\n", 1).unwrap();
        let Calls::Known(list) = read.calls else {
            panic!()
        };
        state.calls.insert("c.0.0".into(), Read::Done(list));
        assert_eq!(shown(&state, 9)[3], "memset");
    }

    #[test]
    fn names_each_caller_once() {
        let text = "3 places go to Alloc:\n  00100104  jal 0x100200                     in Init+0x4\n  00100110  jal 0x100200                     in Init+0x10\n  00100400  jal 0x100200\n";
        assert_eq!(
            callers(text),
            [(0x100104, "Init".into()), (0x100400, "00100400".to_owned())]
        );
    }
}
