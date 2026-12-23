//! Ask Claude in the Disassembly's and Memory's context menus: a question about the line or the bytes under the
//! mouse, sent with that code or memory as it is now, so Claude starts from what you see.

use std::fmt::Write as _;

use gpui_kit::{
    App, AsyncWindowContext, Context, Window,
    component::menu::{PopupMenu, PopupMenuItem},
};

use super::{
    ai_code::{around, listing, name_at},
    ai_studio,
    cdp::pb,
    memory::ascii,
    memory_edits::Source,
};
use crate::workbench::quick_input;

/// The instructions sent before the line asked about, and from it on.
const BEFORE: u32 = 8;
const FROM: u32 = 24;
const ROW: u64 = 16;
/// The most memory sent; Claude reads the rest itself.
const MOST: u64 = 512;

/// A line of Disassembly.
#[derive(Clone)]
pub(super) struct Code {
    pub cpu: String,
    pub space: String,
    pub address: u64,
}

/// Bytes in Memory: those selected, or the one under the mouse.
#[derive(Clone)]
pub(super) struct Bytes {
    pub space: String,
    /// Where the space's addresses start as shown.
    pub base: u64,
    pub first: u64,
    pub length: u64,
}

const FUNCTION: &str = "What does the function this is in do? Read all of it with code_listing, see who calls it with code_callers and what it calls with code_callgraph, and check the labels there with label_at. Explain it, suggest names for it and the data it uses, and add the labels with label_add once you are sure.";
const LINE: &str = "What does this instruction do here? Say where the values it uses come from and what its result is used for.";
const WHAT: &str = "What is this? Check its label with label_at and its value across snapshots with code_value_history, then find what reads and writes it with the emulator's watchpoints or trace. Tell me what it is, and label it with label_add once you are sure.";
const LAYOUT: &str = "Work out how this memory is laid out: which fields there are, their offsets, sizes and types, and what each is likely for. Say which you are sure of and which are guesses.";

/// The Disassembly's Ask Claude submenu.
pub(super) fn code_menu(
    menu: PopupMenu,
    of: Code,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    menu.submenu("Ask Claude", window, cx, move |menu, _, _| {
        let (function, line, typed) = (of.clone(), of.clone(), of.clone());
        menu.item(
            PopupMenuItem::new("Explain This Function").on_click(move |_, window, cx| {
                about_code(FUNCTION.into(), function.clone(), window, cx)
            }),
        )
        .item(
            PopupMenuItem::new("Explain This Instruction")
                .on_click(move |_, window, cx| about_code(LINE.into(), line.clone(), window, cx)),
        )
        .separator()
        .item(
            PopupMenuItem::new("Ask a Question\u{2026}").on_click(move |_, window, cx| {
                let of = typed.clone();
                ask(
                    format!("Ask Claude about {:08X}", of.address),
                    move |question, window, cx| about_code(question, of.clone(), window, cx),
                    window,
                    cx,
                )
            }),
        )
    })
}

/// Memory's Ask Claude submenu; `of` tells what is selected when an item is chosen.
pub(super) fn memory_menu(
    menu: PopupMenu,
    of: impl Fn(&App) -> Bytes + Clone + 'static,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    menu.submenu("Ask Claude", window, cx, move |menu, _, _| {
        let (what, layout, typed) = (of.clone(), of.clone(), of.clone());
        menu.item(
            PopupMenuItem::new("What Is This?")
                .on_click(move |_, window, cx| about_memory(WHAT.into(), what(cx), window, cx)),
        )
        .item(
            PopupMenuItem::new("Work Out the Layout")
                .on_click(move |_, window, cx| about_memory(LAYOUT.into(), layout(cx), window, cx)),
        )
        .separator()
        .item(
            PopupMenuItem::new("Ask a Question\u{2026}").on_click(move |_, window, cx| {
                let of = typed(cx);
                ask(
                    format!("Ask Claude about {:08X}", of.base + of.first),
                    move |question, window, cx| about_memory(question, of.clone(), window, cx),
                    window,
                    cx,
                )
            }),
        )
    })
}

/// A typed question; nothing typed asks nothing.
fn ask(
    placeholder: String,
    then: impl Fn(String, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    quick_input::prompt(
        placeholder,
        move |question, window, cx| {
            let question = question.trim();
            if !question.is_empty() {
                then(question.to_owned(), window, cx);
            }
        },
        window,
        cx,
    );
}

fn about_code(question: String, of: Code, window: &mut Window, cx: &mut App) {
    window
        .spawn(cx, async move |cx: &mut AsyncWindowContext| {
            // Code that cannot be read is asked about by its address alone.
            let code = around(cx, &of.cpu, &of.space, of.address, BEFORE, FROM)
                .await
                .unwrap_or_default();
            let _ = cx.update(|window, cx| {
                let text = code_message(cx, &question, &of, &code);
                ai_studio::ask_claude(text, window, cx)
            });
        })
        .detach();
}

fn named(name: Option<String>) -> String {
    name.map(|n| format!(" ({n})")).unwrap_or_default()
}

fn code_message(cx: &App, question: &str, of: &Code, code: &[pb::Instruction]) -> String {
    let name = named(name_at(cx, &of.space, of.address));
    let mut out = format!(
        "{question}\n\nThis is about {:08X}{name} on {}",
        of.address, of.cpu
    );
    if code.is_empty() {
        out.push('.');
    } else {
        let list = listing(cx, &of.space, code);
        let _ = write!(out, ":\n```listing\n{}\n```", list.trim_end());
    }
    out
}

/// The whole rows to send for a selection: at least the rows beside it, at most `MOST` bytes.
fn rows(first: u64, length: u64) -> (u64, u64) {
    let (mut from, mut end) = (first / ROW * ROW, (first + length).div_ceil(ROW) * ROW);
    if end - from <= ROW {
        from = from.saturating_sub(ROW);
        end += ROW;
    }
    (from, (end - from).min(MOST))
}

fn about_memory(question: String, of: Bytes, window: &mut Window, cx: &mut App) {
    let source = Source::of(&of.space, cx);
    window
        .spawn(cx, async move |cx: &mut AsyncWindowContext| {
            let (from, length) = rows(of.first, of.length);
            let read = match source {
                Some(s) => s.read(&of.space, from, length, cx).await.ok(),
                None => None,
            };
            let _ = cx.update(|window, cx| {
                let name = named(name_at(cx, &of.space, of.first));
                let text = memory_message(&question, &of, &name, from, read.as_ref());
                ai_studio::ask_claude(text, window, cx)
            });
        })
        .detach();
}

fn memory_message(
    question: &str,
    of: &Bytes,
    name: &str,
    from: u64,
    read: Option<&pb::ReadMemoryReply>,
) -> String {
    let first = of.base + of.first;
    let place = match of.length {
        0 | 1 => format!("{first:08X}{name}"),
        n => format!("{n} bytes from {first:08X}{name}"),
    };
    let mut out = format!("{question}\n\nThis is about {place} in {}", of.space);
    let Some(read) = read.filter(|r| !r.data.is_empty()) else {
        out.push('.');
        return out;
    };
    let dump = dump(of.base + from, read);
    let _ = write!(out, ":\n```memory\n{}\n```", dump.trim_end());
    if of.first + of.length > from + read.data.len() as u64 {
        out.push_str("\nOnly the start of it is here: read the rest yourself.");
    }
    out
}

/// Rows of an address, its bytes and their text; `??` for bytes that cannot be read.
fn dump(at: u64, read: &pb::ReadMemoryReply) -> String {
    let readable = |i: u64| {
        !read
            .unreadable
            .iter()
            .any(|u| i >= u.offset && i - u.offset < u.length)
    };
    let mut out = String::new();
    for (row, bytes) in read.data.chunks(ROW as usize).enumerate() {
        let start = row as u64 * ROW;
        let (mut hex, mut text) = (String::new(), String::new());
        for (i, b) in (start..).zip(bytes) {
            if readable(i) {
                let _ = write!(hex, "{b:02X} ");
                text.push(ascii(*b));
            } else {
                hex.push_str("?? ");
                text.push(' ');
            }
        }
        let _ = writeln!(out, "{:08X}  {hex:<48} {text}", at + start);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sends_whole_rows_around_what_is_selected() {
        assert_eq!(rows(0x105, 1), (0xf0, 0x30));
        assert_eq!(rows(0x5, 1), (0, 0x20));
        assert_eq!(rows(0x108, 0x20), (0x100, 0x30));
        assert_eq!(rows(0x100, 0x10000), (0x100, MOST));
    }

    #[test]
    fn writes_the_bytes_and_where_they_are() {
        let of = Bytes {
            space: "ee".into(),
            base: 0x1000,
            first: 2,
            length: 40,
        };
        let read = pb::ReadMemoryReply {
            data: (0x41..0x55).collect(),
            unreadable: vec![pb::ByteSpan {
                offset: 1,
                length: 1,
            }],
        };
        let text = memory_message("What is it?", &of, " (lives)", 0, Some(&read));
        assert!(text.starts_with(
            "What is it?\n\nThis is about 40 bytes from 00001002 (lives) in ee:\n```memory\n"
        ));
        assert!(text.contains(
            "\n00001000  41 ?? 43 44 45 46 47 48 49 4A 4B 4C 4D 4E 4F 50  A CDEFGHIJKLMNOP\n00001010  51 52 53 54 "
        ));
        assert!(text.ends_with("read the rest yourself."));
        // Memory that cannot be read is asked about all the same.
        let text = memory_message("What is it?", &of, "", 0, None);
        assert!(text.ends_with("00001002 in ee."));
    }
}
