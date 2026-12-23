//! The patch card: memory of the game Claude changed, before and after side by side, with Undo.

use gpui_kit::{
    AnyElement, App, Entity, InteractiveElement, IntoElement, ParentElement, Rgba, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px, rgba,
};
use serde_json::Value;

use super::{As, ChatSession, button, code_block, colour, icon, links, muted, small_action};
use crate::{base::icons, contrib::console::patches, theme};

const LINE: f32 = 18.;
const PAD: f32 = 4.;
/// Rows of bytes shown of each side.
const ROWS: usize = 16;

/// Rows of an address and 8 bytes: the chat is narrow.
fn dump(at: u64, bytes: &[u8]) -> String {
    let rows = bytes.chunks(8).take(ROWS).enumerate();
    let rows = rows.map(|(i, b)| format!("{:08X}  {}", at + i as u64 * 8, patches::hex_of(b)));
    rows.collect::<Vec<_>>().join("\n")
}

/// A few bytes as the number they may be: "99 → 5", and as floats when both look like ones.
fn meaning(before: &[u8], after: &[u8]) -> Option<String> {
    if !matches!(before.len(), 1 | 2 | 4) {
        return None;
    }
    let n = |b: &[u8]| b.iter().rev().fold(0u32, |v, b| v << 8 | u32::from(*b));
    let (a, b) = (n(before), n(after));
    let float = |v: u32| {
        let f = f32::from_bits(v);
        (v == 0 || (1e-4..1e7).contains(&f.abs())).then_some(f)
    };
    if before.len() == 4
        && a | b != 0
        && let (Some(x), Some(y)) = (float(a), float(b))
    {
        return Some(format!("{x} \u{2192} {y} (float)"));
    }
    Some(format!("{a} \u{2192} {b}"))
}

/// The lines that are not in both, by their number in each.
fn differ(old: &str, new: &str) -> Vec<bool> {
    old.lines()
        .zip(new.lines().map(Some).chain(std::iter::repeat(None)))
        .map(|(a, b)| Some(a) != b)
        .collect()
}

pub(super) fn render(value: &Value, session: Entity<ChatSession>, cx: &App) -> Option<AnyElement> {
    let s = |k: &str| value.get(k).and_then(Value::as_str);
    let id = s("id")?.to_owned();
    let address = value.get("address")?.as_u64()?;
    let (before, after) = (
        patches::bytes_of(s("before")?)?,
        patches::bytes_of(s("after")?)?,
    );
    let undone = value.get("undone").and_then(Value::as_bool) == Some(true);
    let code = value.get("code").and_then(Value::as_array).and_then(|c| {
        Some((
            c.first()?.as_str()?.trim_end().to_owned(),
            c.get(1)?.as_str()?.trim_end().to_owned(),
        ))
    });
    let is_code = code.is_some();
    let little = meaning(&before, &after).filter(|_| !is_code);
    let (old, new) = code.unwrap_or_else(|| (dump(address, &before), dump(address, &after)));
    let side = |title: &'static str, text: &str, other: &str, tint: Rgba, off: bool| {
        div()
            .when(off, |d| d.opacity(0.55))
            .child(
                div()
                    .px(px(8.))
                    .pt(px(3.))
                    .text_size(px(11.))
                    .text_color(muted())
                    .child(title),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{title}-{id}")))
                    .max_h(px(160.))
                    .overflow_scroll()
                    .child(
                        div()
                            .relative()
                            .min_w_full()
                            .whitespace_nowrap()
                            .children(
                                differ(text, other)
                                    .into_iter()
                                    .enumerate()
                                    .filter(|d| d.1)
                                    .map(|(n, _)| {
                                        div()
                                            .absolute()
                                            .left_0()
                                            .right_0()
                                            .top(px(PAD + n as f32 * LINE))
                                            .h(px(LINE))
                                            .bg(tint)
                                    }),
                            )
                            .child(
                                code_block(format!("{title}-text-{id}"), text, &As::Output, cx)
                                    .relative()
                                    .py(px(PAD))
                                    .line_height(px(LINE))
                                    .bg(rgba(0)),
                            ),
                    ),
            )
    };
    let more = before.len().div_ceil(8).saturating_sub(ROWS);
    let switch = {
        let id = id.clone();
        let label = if undone { "Apply Again" } else { "Undo" };
        button(format!("switch-{id}"), label, false)
            .on_click(move |_, _, cx| session.update(cx, |s, cx| s.switch_patch(&id, false, cx)))
    };
    let size = match before.len() {
        1 => "1 byte".to_owned(),
        n => format!("{n} bytes"),
    };
    let detail = match (undone, little) {
        (true, _) => format!("{size}, undone"),
        (_, Some(little)) => little,
        _ => size,
    };
    Some(
        div()
            .rounded(px(6.))
            .overflow_hidden()
            .border_1()
            .border_color(colour::border())
            .bg(theme::editor_bg())
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(4.))
                    .bg(colour::toolbar())
                    .border_b_1()
                    .border_color(colour::border())
                    .text_size(px(12.))
                    .child(icon(icons::EDIT, px(14.)).text_color(colour::label()))
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("Patch"),
                    )
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_color(colour::address())
                            .child(format!("{address:08X}")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(muted())
                            .child(detail),
                    )
                    .child(div().text_size(px(11.)).child(small_action(
                        format!("patch-go-{id}"),
                        if is_code { "Disassembly" } else { "Memory" },
                        "Show this address there",
                        move |window, cx| {
                            if is_code {
                                links::show_code(address, window, cx)
                            } else {
                                links::show_memory(address, window, cx)
                            }
                        },
                    )))
                    .child(switch),
            )
            .child(side("Before", &old, &new, rgba(0xf8514926), !undone))
            .child(side("After", &new, &old, rgba(0x3fb95026), undone))
            .when(more > 0 && !is_code, |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .pb(px(4.))
                        .text_size(px(11.))
                        .text_color(muted())
                        .child(format!("\u{2026} {more} more rows")),
                )
            })
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_changed() {
        assert_eq!(
            meaning(&[99, 0, 0, 0], &[5, 0, 0, 0]).as_deref(),
            Some("99 \u{2192} 5")
        );
        assert_eq!(
            meaning(&1f32.to_le_bytes(), &2.5f32.to_le_bytes()).as_deref(),
            Some("1 \u{2192} 2.5 (float)")
        );
        assert_eq!(meaning(&[0; 8], &[1; 8]), None);
        assert_eq!(differ("a\nb\nc", "a\nx\nc"), [false, true, false]);
        assert_eq!(
            dump(0x10, &[1; 9]),
            "00000010  01 01 01 01 01 01 01 01\n00000018  01"
        );
    }
}
