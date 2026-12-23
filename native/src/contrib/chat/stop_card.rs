//! The card over the input while the game is stopped at a breakpoint, watchpoint or exception: why, the code there,
//! the registers it uses, and Claude to ask about it. It follows steps, and goes when the game runs.

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, component::tooltip::Tooltip, div,
    prelude::FluentBuilder, px, rgb, rgba,
};

use super::{As, ChatView, button, code_block, colour, icon, links, muted, small_action};
use crate::{
    base::{icons, storage},
    contrib::console::stopped::{self, Register, Stopped},
    platform::{code_colors, commands},
    theme,
    workbench::{parts::action_button, quick_input},
};

/// Whether the card is folded to its header.
const FOLDED: &str = "chat.stopFolded";
/// Whether it lists every register or those the code there uses.
const ALL: &str = "chat.stopAllRegisters";
const LINE: f32 = 18.;
const PAD: f32 = 6.;

pub(super) fn render(view: &ChatView, cx: &mut Context<ChatView>) -> Option<AnyElement> {
    if !super::view_on(cx, "chat.view.stops") {
        return None;
    }
    let stop = stopped::shown(cx)?;
    let folded = storage::get_bool(FOLDED, false);
    let queued = view.session.read(cx).busy;
    let ask = |id: &'static str, label, primary| button(id, label, primary).flex_none();
    let go = |id: &'static str, glyph, tip: &'static str, command: &'static str| {
        action_button(id, glyph)
            .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
            .on_click(move |_, window, cx| commands::execute(command, window, cx))
    };
    let pc = stop.pc;
    let actions = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .px(px(8.))
        .py(px(6.))
        .text_size(px(11.))
        .child(
            ask("stop-why", "Ask Claude Why", true)
                .tooltip(move |w, cx| {
                    Tooltip::new(if queued {
                        "Send where it stopped, the code and the registers, once Claude finishes"
                    } else {
                        "Send where it stopped, the code and the registers"
                    })
                    .build(w, cx)
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if let Some(stop) = stopped::now(cx) {
                        this.send_text(stop.message(None), Vec::new(), cx);
                    }
                })),
        )
        .child(ask("stop-ask", "Ask\u{2026}", false).on_click(cx.listener(
            |_, _: &ClickEvent, window, cx| {
                let view = cx.entity().downgrade();
                // As it is now: the game may have gone on by the time the question is typed.
                let Some(about) = stopped::now(cx) else {
                    return;
                };
                quick_input::prompt(
                    "Ask Claude about this stop",
                    move |question, _, cx| {
                        let question = question.trim();
                        if !question.is_empty() {
                            let text = about.message(Some(question));
                            let _ =
                                view.update(cx, |this, cx| this.send_text(text, Vec::new(), cx));
                        }
                    },
                    window,
                    cx,
                );
            },
        )))
        .child(div().flex_1())
        .child(go(
            "stop-continue",
            icons::DEBUG_CONTINUE,
            "Continue (F5)",
            "console.resume",
        ))
        .child(go(
            "stop-over",
            icons::DEBUG_STEP_OVER,
            "Step Over (F10)",
            "console.stepOver",
        ))
        .child(go(
            "stop-into",
            icons::DEBUG_STEP_INTO,
            "Step Into (F11)",
            "console.stepInto",
        ))
        .child(
            action_button("stop-go", icons::GO_TO_FILE)
                .tooltip(|w, cx| Tooltip::new("Show this address in the Disassembly").build(w, cx))
                .on_click(move |_, window, cx| links::show_code(pc, window, cx)),
        );
    Some(
        div()
            .mx(px(10.))
            .mt(px(4.))
            .flex_none()
            .rounded(px(8.))
            .overflow_hidden()
            .bg(colour::toolbar())
            .border_1()
            .border_color(colour::border())
            .text_size(px(12.))
            .child(head(&stop, folded))
            .when(!folded, |d| {
                d.child(
                    div()
                        .id("stop-body")
                        .max_h(px(360.))
                        .overflow_y_scroll()
                        .when(!stop.detail.is_empty(), |d| {
                            d.child(
                                div()
                                    .px(px(10.))
                                    .pb(px(5.))
                                    .text_color(muted())
                                    .child(stop.detail.clone()),
                            )
                        })
                        .when(!stop.code.is_empty(), |d| d.child(code(&stop, cx)))
                        .child(registers(&stop))
                        .when(!stop.callers.is_empty(), |d| {
                            d.child(
                                div()
                                    .border_t_1()
                                    .border_color(colour::border())
                                    .child(callers(&stop, cx)),
                            )
                        }),
                )
                .child(
                    div()
                        .border_t_1()
                        .border_color(colour::border())
                        .child(actions),
                )
            })
            .into_any_element(),
    )
}

fn head(stop: &Stopped, folded: bool) -> impl IntoElement {
    let at = format!("{} {:08X}", stop.cpu, stop.pc);
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .py(px(5.))
        .child(icon(icons::DEBUG_PAUSE, px(14.)).text_color(colour::current()))
        .child(
            div()
                .flex_none()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(stop.title),
        )
        .child(
            div()
                .flex_none()
                .font_family(theme::MONO_FONT)
                .text_color(colour::address())
                .child(at),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(muted())
                .children(stop.place.clone()),
        )
        .child(
            action_button(
                "stop-fold",
                if folded {
                    icons::CHEVRON_UP
                } else {
                    icons::CHEVRON_DOWN
                },
            )
            .tooltip(move |w, cx| {
                Tooltip::new(if folded {
                    "Show the code and registers"
                } else {
                    "Fold"
                })
                .build(w, cx)
            })
            .on_click(move |_, _, cx| {
                storage::set(FOLDED, !folded);
                cx.refresh_windows();
            }),
        )
        .child(
            action_button("stop-close", icons::CLOSE)
                .tooltip(|w, cx| {
                    Tooltip::new("Close (it comes back at the next stop)").build(w, cx)
                })
                .on_click(|_, _, cx| stopped::dismiss(cx)),
        )
}

/// The listing, with the line that runs next marked.
fn code(stop: &Stopped, cx: &App) -> impl IntoElement {
    div()
        .id("stop-code")
        .overflow_x_scroll()
        .bg(theme::editor_bg())
        .child(
            div()
                .relative()
                .min_w_full()
                .whitespace_nowrap()
                .children(stop.line.map(|n| {
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(PAD + n as f32 * LINE))
                        .h(px(LINE))
                        .bg(rgba(0xffcc0026))
                }))
                .child(
                    code_block("stop-listing".into(), &stop.code, &As::Output, cx)
                        .relative()
                        .py(px(PAD))
                        .line_height(px(LINE))
                        .bg(rgba(0)),
                ),
        )
}

fn registers(stop: &Stopped) -> impl IntoElement {
    let palette = code_colors::current();
    let all = storage::get_bool(ALL, false);
    let differ = stop.registers != stop.all && !stop.all.is_empty();
    let list = if all && differ {
        &stop.all
    } else {
        &stop.registers
    };
    // As Disassembly's registers pane colours them.
    let cell = |r: &Register| {
        div()
            .flex()
            .flex_none()
            .gap(px(6.))
            .child(
                div()
                    .text_color(palette.register(&r.name).unwrap_or(palette.text))
                    .child(r.name.clone()),
            )
            .child(
                div()
                    .text_color(if r.changed {
                        rgb(0xf48771)
                    } else {
                        rgb(0xc586c0)
                    })
                    .child(r.value.clone()),
            )
    };
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .px(px(10.))
        .py(px(PAD))
        .gap_x(px(14.))
        .gap_y(px(2.))
        .font_family(theme::MONO_FONT)
        .text_size(px(12.))
        .children(list.iter().map(cell))
        .when(differ, |d| {
            d.child(
                div()
                    .font_family(theme::UI_FONT)
                    .text_size(px(11.))
                    .child(small_action(
                        "stop-registers",
                        if all { "Used Here" } else { "All Registers" },
                        "Show every register, or those the code here uses",
                        move |_, cx| {
                            storage::set(ALL, !all);
                            cx.refresh_windows();
                        },
                    )),
            )
        })
}

fn callers(stop: &Stopped, cx: &App) -> impl IntoElement {
    let text = stop.callers.join("  \u{2190}  ");
    div()
        .flex()
        .items_center()
        .px(px(10.))
        .child(div().flex_none().text_color(muted()).child("Called from"))
        .child(
            code_block("stop-callers".into(), &text, &As::Output, cx)
                .flex_1()
                .min_w_0()
                .bg(rgba(0)),
        )
}

/// A message's text, its fenced blocks (code sent from Studio) coloured as everywhere else.
pub(super) fn message(id: &str, text: &str, cx: &App) -> Vec<AnyElement> {
    blocks(text)
        .into_iter()
        .enumerate()
        .map(|(n, (lang, text))| match lang {
            None => div().child(text.to_owned()).into_any_element(),
            Some(lang) => div()
                .id(SharedString::from(format!("sent-{id}-{n}")))
                .my(px(4.))
                .max_h(px(220.))
                .overflow_scroll()
                .whitespace_nowrap()
                .flex()
                .child(
                    code_block(
                        format!("sent-text-{id}-{n}"),
                        text,
                        &As::Lang(lang.to_owned()),
                        cx,
                    )
                    .flex_none()
                    .min_w_full(),
                )
                .into_any_element(),
        })
        .collect()
}

/// A text cut at its fences: what is between them with their language, the rest without. A fence never closed is
/// text as typed.
fn blocks(text: &str) -> Vec<(Option<&str>, &str)> {
    let mut out: Vec<(Option<&str>, &str)> = Vec::new();
    let (mut plain, mut at) = (0, 0);
    // The open fence: where it is, its marks, its language and where its code starts.
    let mut open: Option<(usize, &str, &str, usize)> = None;
    for line in text.split_inclusive('\n') {
        let end = at + line.len();
        let mark = line.trim_end();
        let ticks = mark.len() - mark.trim_start_matches('`').len();
        match open {
            Some((from, fence, lang, start)) if mark == fence => {
                out.push((None, &text[plain..from]));
                out.push((Some(lang), &text[start..at]));
                plain = end;
                open = None;
            }
            None if ticks >= 3 && !mark[ticks..].contains('`') => {
                open = Some((at, &mark[..ticks], mark[ticks..].trim(), end));
            }
            _ => {}
        }
        at = end;
    }
    out.push((None, &text[plain..]));
    out.iter_mut().for_each(|b| b.1 = b.1.trim_matches('\n'));
    out.retain(|b| !b.1.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::blocks;

    #[test]
    fn cuts_a_message_at_its_fences() {
        let text =
            "Why?\n\nHere:\n```listing\n  00100000  nop\n```\n\n```registers\na0 = 1\n```\nDone";
        assert_eq!(
            blocks(text),
            [
                (None, "Why?\n\nHere:"),
                (Some("listing"), "  00100000  nop"),
                (Some("registers"), "a0 = 1"),
                (None, "Done"),
            ]
        );
        assert_eq!(
            blocks("````\n```\nx\n```\n````"),
            [(Some(""), "```\nx\n```")]
        );
        assert_eq!(blocks("a\n```c\nb"), [(None, "a\n```c\nb")]);
        assert_eq!(blocks("plain ```x``` text"), [(None, "plain ```x``` text")]);
    }
}
