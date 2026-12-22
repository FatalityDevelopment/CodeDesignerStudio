//! The Cheats pane of Run and Debug (`web/src/contrib/console/cheatsView.tsx`), as Code Designer's Cheats tab: type
//! or paste raw codes or Code Designer Script, Compile, Send once or to the cheat engine, or add them to the Cheat
//! Manager's list.

use gpui_kit::{
    AnyElement, App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Global,
    InteractiveElement, IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled,
    Subscription, Window,
    component::Sizable,
    component::input::{InputEvent, Textarea, TextareaState},
    component::menu::{DropdownMenu, PopupMenuItem},
    div,
    prelude::FluentBuilder,
    px, relative, rgb,
};

use super::{
    cheats::{self, CdsResult},
    target,
};
use crate::{
    base::{
        icons::{self, icon},
        storage,
    },
    platform::commands,
    theme,
};

/// The name codes sent from this pane run under in the cheat engine.
const PANEL_CHEAT: &str = "code entry";

pub struct CheatsPanel {
    focus: FocusHandle,
    input: Entity<TextareaState>,
    once: bool,
    busy: bool,
    result: Option<CdsResult>,
    message: Option<(String, bool)>,
    _subscription: Subscription,
}

struct Panel(Entity<CheatsPanel>);
impl Global for Panel {}

impl CheatsPanel {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx).auto_grow(6, 18).placeholder(
                "#Infinite Health\n20123456 000003E8\n\n#Moon jump (CDS)\nfreeze half $00347A52 = 03E7",
            );
            s.set_value(
                storage::get_string("cheatsView.text").unwrap_or_default(),
                window,
                cx,
            );
            s
        });
        let subscription = cx.subscribe(&input, |_, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                storage::set_soon(cx, "cheatsView.text", input.read(cx).value().to_string());
            }
        });
        Self {
            focus: cx.focus_handle(),
            input,
            once: storage::get_string("cheatsView.mode").as_deref() == Some("once"),
            busy: false,
            result: None,
            message: None,
            _subscription: subscription,
        }
    }

    fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }

    /// Compiles the text; `then` gets the result when it compiled.
    fn compile(
        &mut self,
        then: Option<fn(&mut Self, CdsResult, &mut Context<Self>)>,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        let source = self.text(cx);
        self.busy = true;
        self.message = None;
        cx.notify();
        let weak = cx.entity().downgrade();
        cheats::compile(cx, source, move |r, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                this.result = Some(r.clone());
                if let Some(then) = then {
                    then(this, r, cx);
                }
                cx.notify();
            });
        });
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        self.compile(
            Some(|this, r, cx| {
                if r.errors {
                    this.message = Some(("The codes have errors and were not sent.".into(), true));
                    return;
                }
                let weak = cx.entity().downgrade();
                let done = move |result: Result<String, String>, cx: &mut App| {
                    let _ = weak.update(cx, |this, cx| {
                        this.message = Some(match result {
                            Ok(t) => (t, false),
                            Err(e) => (e, true),
                        });
                        cx.notify();
                    });
                };
                if this.once {
                    cheats::send_once(cx, r.code_list(), done);
                } else {
                    cheats::send_to_engine(cx, PANEL_CHEAT.into(), r.code_list(), done);
                }
            }),
            cx,
        );
    }

    fn add_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text(cx);
        let pasted = cheats::parse_pasted(&text);
        let raw_lines = text
            .lines()
            .filter(|l| cheats::is_raw_line(l.trim()))
            .count();
        let pasted_lines: usize = pasted.iter().map(|c| c.source.lines().count()).sum();
        let list = if !pasted.is_empty() && pasted_lines == raw_lines {
            pasted
        } else {
            vec![cheats::Cheat {
                name: "New cheat".into(),
                enabled: true,
                source: text.trim().to_owned(),
                ..Default::default()
            }]
        };
        cheats::add_cheats(cx, list);
        commands::execute("console.cheatManager", window, cx);
    }
}

impl gpui_kit::Focusable for CheatsPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn tool(
    id: &'static str,
    glyph: icons::Glyph,
    label: Option<&'static str>,
    enabled: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(24.))
        .px(px(6.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme::input_border())
        .bg(theme::input_bg())
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::dropdown_border()))
        })
        .child(icon(glyph, px(14.)))
        .children(label)
}

impl Render for CheatsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = target::is_connected(cx);
        let has_text = !self.text(cx).trim().is_empty();
        let busy = self.busy;
        let once = self.once;
        let weak = cx.entity().downgrade();
        let mode = gpui_kit::component::button::Button::new("cheats-mode")
            .label(if once {
                "Once (memory write)"
            } else {
                "Engine (every frame)"
            })
            .dropdown_caret(true)
            .xsmall()
            .dropdown_menu(move |mut menu, _, _| {
                for (value, title) in [
                    (false, "Engine (every frame)"),
                    (true, "Once (memory write)"),
                ] {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(title).checked(value == once).on_click(
                        move |_, _, cx| {
                            storage::set("cheatsView.mode", if value { "once" } else { "engine" });
                            let _ = weak.update(cx, |this, cx| {
                                this.once = value;
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            });
        let mut out = div()
            .id("cheats-view")
            .track_focus(&self.focus)
            .px(px(12.))
            .py(px(6.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(12.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme::input_border())
                    .bg(theme::input_bg())
                    .child(Textarea::new(&self.input).appearance(false)),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(4.))
                    .child(
                        tool(
                            "cheats-compile",
                            icons::SYMBOL_EVENT,
                            Some(if busy { "Compiling…" } else { "Compile" }),
                            has_text && !busy,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.compile(None, cx))),
                    )
                    .child(
                        tool("cheats-add", icons::ADD, Some("Add to List"), has_text).on_click(
                            cx.listener(|this, _, window, cx| this.add_to_list(window, cx)),
                        ),
                    )
                    .child(
                        tool("cheats-manager", icons::SPARKLE, Some("Manager"), true).on_click(
                            |_, window, cx| commands::execute("console.cheatManager", window, cx),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(4.))
                    .child(mode)
                    .child(
                        tool(
                            "cheats-send",
                            icons::PLAY,
                            Some("Send"),
                            connected && has_text && !busy,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if connected {
                                this.send(cx)
                            }
                        })),
                    )
                    .child(
                        tool("cheats-stop", icons::DEBUG_STOP, None, connected).on_click(
                            cx.listener(|this, _, _, cx| {
                                cheats::remove_from_engine(cx, PANEL_CHEAT.into());
                                this.message = Some((
                                    "The cheat engine no longer applies the code entry codes."
                                        .into(),
                                    false,
                                ));
                                cx.notify();
                            }),
                        ),
                    ),
            );
        if let Some((text, error)) = &self.message {
            out = out.child(
                div()
                    .text_size(px(12.))
                    .line_height(relative(1.4))
                    .text_color(if *error {
                        rgb(0xf48771)
                    } else {
                        theme::description_foreground()
                    })
                    .child(text.clone()),
            );
        }
        if let Some(r) = &self.result {
            let codes = r.codes_text();
            let copy = codes.clone();
            out = out.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .text_color(theme::description_foreground())
                            .child(div().flex_1().child(cheats::plural(r.codes.len(), "code")))
                            .child(
                                crate::workbench::parts::action_button(
                                    "cheats-use",
                                    icons::ARROW_UP,
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| {
                                        let codes = this
                                            .result
                                            .as_ref()
                                            .map(|r| r.codes_text())
                                            .unwrap_or_default();
                                        this.input
                                            .update(cx, |s, cx| s.set_value(codes, window, cx));
                                    },
                                )),
                            )
                            .child(
                                crate::workbench::parts::action_button("cheats-copy", icons::COPY)
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy.clone(),
                                        ))
                                    }),
                            ),
                    )
                    .children(r.diagnostics.iter().map(|d| {
                        div()
                            .text_size(px(12.))
                            .text_color(if d.error {
                                rgb(0xf48771)
                            } else {
                                rgb(0xcca700)
                            })
                            .child(format!("{}:{} {}", d.line, d.column, d.message))
                    }))
                    .when(!codes.is_empty(), |d| {
                        d.child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(12.))
                                .whitespace_normal()
                                .children(
                                    codes
                                        .lines()
                                        .map(|l| div().child(l.to_owned()))
                                        .collect::<Vec<_>>(),
                                ),
                        )
                    }),
            );
        }
        out
    }
}

/// The pane: the panel, made the first time it is drawn.
pub fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let panel = match cx.try_global::<Panel>() {
        Some(p) => p.0.clone(),
        None => {
            let panel = cx.new(|cx| CheatsPanel::new(window, cx));
            cx.set_global(Panel(panel.clone()));
            panel
        }
    };
    panel.into_any_element()
}
