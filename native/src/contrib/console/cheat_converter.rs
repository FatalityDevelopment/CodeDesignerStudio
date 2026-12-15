//! Convert Cheat Codes (`web/src/contrib/cheats/cheatConverter.tsx`): paste a code list, pick (or let it detect) its
//! format and the one wanted; the consoles' cheat formats come from the registry (`platform::cheats`; the PS2's:
//! every device omniconvert knows). Titles and descriptions are kept.

use std::collections::HashMap;

use gpui_kit::{
    App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window,
    component::Sizable,
    component::button::Button,
    component::input::{Input, InputEvent, InputState, Textarea, TextareaState},
    component::menu::{DropdownMenu, PopupMenuItem},
    div,
    prelude::FluentBuilder,
    px, relative, rgb,
};
use serde_json::{Value, json};

use super::{cheats, target};
use crate::{
    base::{
        icons::{self, icon},
        storage,
    },
    platform::{
        cheats::{
            self as formats, CheatFormat, CheatOption, OptionKind, OptionValue, OptionValues,
        },
        commands,
    },
    theme,
    workbench::parts,
};

pub const CONVERTER: &str = "cheats.converter";
const STORAGE: &str = "cheatConverter";

pub struct CheatConverter {
    focus: FocusHandle,
    /// The console chosen ("" until one is).
    console: String,
    /// The format the text is in; "" to detect it.
    from: String,
    /// The format wanted; "" for the console's raw one.
    to: String,
    values: OptionValues,
    input: Entity<TextareaState>,
    output: Entity<TextareaState>,
    /// Hex and number options' fields, and whether what they hold reads as a number.
    fields: HashMap<&'static str, (Entity<InputState>, bool, Subscription)>,
    detected: Option<CheatFormat>,
    result: Result<String, String>,
    copied: bool,
    _subscriptions: Vec<Subscription>,
}

fn remembered() -> Value {
    storage::get(STORAGE).unwrap_or(Value::Null)
}

fn text_of(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// A console's name, from its pack.
fn console_name(id: &str) -> String {
    crate::contrib::packs::for_console(id)
        .map(|p| p.console_name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.to_owned())
}

impl CheatConverter {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = remembered();
        let values: OptionValues = saved
            .get("options")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| {
                let value = match v {
                    Value::Bool(b) => OptionValue::Bool(*b),
                    v => OptionValue::Number(v.as_u64()? as u32),
                };
                Some((k.clone(), value))
            })
            .collect();
        let text = text_of(&saved, "text");
        let input = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx)
                .auto_grow(18, 30)
                .placeholder("\"Game title\"\nInfinite health\n2096F5B8 000000BE");
            s.set_value(text, window, cx);
            s
        });
        let output = cx.new(|cx| TextareaState::new(window, cx).auto_grow(18, 30));
        let subscription =
            cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::Change) {
                    this.convert(window, cx);
                }
            });
        let mut this = Self {
            focus: cx.focus_handle(),
            console: text_of(&saved, "console"),
            from: text_of(&saved, "from"),
            to: text_of(&saved, "to"),
            values,
            input,
            output,
            fields: HashMap::new(),
            detected: None,
            result: Ok(String::new()),
            copied: false,
            _subscriptions: vec![subscription],
        };
        this.convert(window, cx);
        this
    }

    /// The consoles with formats, and the one shown: the chosen one, else the connected one, else the first.
    fn consoles(&self, cx: &App) -> (Vec<String>, String) {
        let mut ids: Vec<String> = Vec::new();
        for f in formats::formats(cx, None) {
            if !ids.iter().any(|c| c == f.console) {
                ids.push(f.console.to_owned());
            }
        }
        ids.retain(|c| !cheats::console_formats(cx, c).is_empty());
        let preferred = target::description(cx)
            .and_then(|d| d.system.as_ref())
            .map(|s| s.id.clone());
        let current = [Some(self.console.clone()), preferred]
            .into_iter()
            .flatten()
            .find(|c| ids.contains(c))
            .or_else(|| ids.first().cloned())
            .unwrap_or_default();
        (ids, current)
    }

    fn formats(&self, cx: &App) -> Vec<CheatFormat> {
        cheats::console_formats(cx, &self.consoles(cx).1)
    }

    /// The format the text is read in (the chosen one, or the one detected) and the one written.
    fn ends(&self, list: &[CheatFormat]) -> (Option<CheatFormat>, Option<CheatFormat>) {
        let from = if self.from.is_empty() {
            self.detected
        } else {
            list.iter().find(|f| f.id == self.from).copied()
        };
        let to = list
            .iter()
            .find(|f| f.id == self.to)
            .or_else(|| list.iter().find(|f| f.raw))
            .or(list.first())
            .copied();
        (from, to)
    }

    fn remember(&self, cx: &App) {
        let options: serde_json::Map<String, Value> = self
            .values
            .iter()
            .map(|(k, v)| {
                (
                    k.clone(),
                    match v {
                        OptionValue::Number(n) => json!(n),
                        OptionValue::Bool(b) => json!(b),
                    },
                )
            })
            .collect();
        storage::set(
            STORAGE,
            json!({
                "console": self.consoles(cx).1,
                "from": self.from,
                "to": self.to,
                "text": self.input.read(cx).value().to_string(),
                "options": options,
            }),
        );
    }

    /// Detects and converts the text again, and shows the result.
    fn convert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let list = self.formats(cx);
        self.detected = if text.trim().is_empty() {
            None
        } else {
            formats::detect(&list, &text)
        };
        let (from, to) = self.ends(&list);
        self.result = match (from, to) {
            (Some(from), Some(to)) if !text.trim().is_empty() => {
                formats::convert(&text, &from, &to, &self.values)
            }
            _ => Ok(String::new()),
        };
        let shown = self.result.clone().unwrap_or_default();
        self.output.update(cx, |s, cx| {
            if s.value().as_ref() != shown {
                s.set_value(shown, window, cx);
            }
        });
        self.copied = false;
        self.remember(cx);
        cx.notify();
    }

    fn set_console(&mut self, console: String, window: &mut Window, cx: &mut Context<Self>) {
        self.console = console;
        self.from.clear();
        self.to.clear();
        self.convert(window, cx);
    }

    fn set_option(
        &mut self,
        id: &str,
        value: OptionValue,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.values.insert(id.to_owned(), value);
        self.convert(window, cx);
    }

    fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        self.convert(window, cx);
    }

    /// Swap: the result becomes the text, in the format it was written in, converted back.
    fn swap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.formats(cx);
        let (Some(from), Some(to)) = self.ends(&list) else {
            return;
        };
        let Ok(out) = self.result.clone() else {
            return;
        };
        if out.is_empty() {
            return;
        }
        self.from = to.id.to_owned();
        self.to = from.id.to_owned();
        self.input.update(cx, |s, cx| s.set_value(out, window, cx));
        self.convert(window, cx);
    }

    /// The field of a hex or number option, made the first time it shows.
    fn field(
        &mut self,
        o: &CheatOption,
        value: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<InputState>, bool) {
        if let Some((state, valid, _)) = self.fields.get(o.id) {
            return (state.clone(), *valid);
        }
        let hex = o.kind == OptionKind::Hex;
        let shown = if hex {
            format!("{value:04X}")
        } else {
            value.to_string()
        };
        let state = cx.new(|cx| {
            let mut s = InputState::new(window, cx);
            s.set_value(shown, window, cx);
            s
        });
        let id = o.id;
        let subscription = cx.subscribe_in(
            &state,
            window,
            move |this, state, e: &InputEvent, window, cx| {
                if !matches!(e, InputEvent::Change) {
                    return;
                }
                let text = state.read(cx).value().trim().to_owned();
                let parsed = if hex {
                    (!text.is_empty() && text.len() <= 8)
                        .then(|| u32::from_str_radix(&text, 16).ok())
                        .flatten()
                } else {
                    text.parse::<u32>().ok()
                };
                if let Some(entry) = this.fields.get_mut(id) {
                    entry.1 = parsed.is_some();
                }
                match parsed {
                    Some(v) => this.set_option(id, OptionValue::Number(v), window, cx),
                    None => cx.notify(),
                }
            },
        );
        self.fields
            .insert(o.id, (state.clone(), true, subscription));
        (state, true)
    }

    fn option_row(
        &mut self,
        options: &[CheatOption],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(18.))
            .gap_y(px(8.))
            .mt(px(10.))
            .text_size(px(12.));
        for o in options {
            let value = self.values.get(o.id).copied().unwrap_or(o.default);
            let id = o.id;
            let control = match o.kind {
                OptionKind::Boolean => {
                    let on = value.flag();
                    let weak = cx.entity().downgrade();
                    div()
                        .id(SharedString::from(format!("cc-opt-{id}")))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .cursor_pointer()
                        .child(tick(on))
                        .child(o.label)
                        .on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.set_option(id, OptionValue::Bool(!on), window, cx)
                            });
                        })
                        .into_any_element()
                }
                OptionKind::Select(choices) => {
                    let current = value.number();
                    let label = choices
                        .iter()
                        .find(|(v, _)| *v == current)
                        .map(|(_, l)| *l)
                        .unwrap_or("");
                    let weak = cx.entity().downgrade();
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(o.label)
                        .child(
                            Button::new(SharedString::from(format!("cc-opt-{id}")))
                                .label(label)
                                .dropdown_caret(true)
                                .xsmall()
                                .dropdown_menu(move |mut menu, _, _| {
                                    for (v, l) in choices {
                                        let weak = weak.clone();
                                        let v = *v;
                                        menu = menu.item(
                                            PopupMenuItem::new(*l).checked(v == current).on_click(
                                                move |_, window, cx| {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        this.set_option(
                                                            id,
                                                            OptionValue::Number(v),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                },
                                            ),
                                        );
                                    }
                                    menu
                                }),
                        )
                        .into_any_element()
                }
                OptionKind::Hex | OptionKind::Number => {
                    let (state, valid) = self.field(o, value.number(), window, cx);
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(o.label)
                        .child(
                            div()
                                .w(px(if o.kind == OptionKind::Hex { 90. } else { 60. }))
                                .font_family(theme::MONO_FONT)
                                .rounded(px(2.))
                                .border_1()
                                .border_color(if valid {
                                    theme::input_border()
                                } else {
                                    rgb(0xbe1100)
                                })
                                .child(Input::new(&state).xsmall().appearance(false)),
                        )
                        .into_any_element()
                }
            };
            row = row.child(
                div()
                    .id(SharedString::from(format!("cc-option-{id}")))
                    .when_some(o.help, |d, help| d.tooltip(tip(help)))
                    .child(control),
            );
        }
        row
    }
}

/// A hover hint.
fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
}

fn tick(checked: bool) -> gpui_kit::Div {
    div()
        .size(px(15.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .bg(theme::input_bg())
        .border_1()
        .border_color(theme::input_border())
        .when(checked, |d| d.child(icon(icons::CHECK, px(13.))))
}

fn bar() -> gpui_kit::Div {
    div().flex().items_center().gap(px(8.)).min_h(px(28.))
}

fn text_box(state: &Entity<TextareaState>, readonly: bool) -> gpui_kit::Div {
    div()
        .font_family(theme::MONO_FONT)
        .text_size(px(13.))
        .rounded(px(2.))
        .border_1()
        .border_color(theme::input_border())
        .bg(theme::input_bg())
        .child(Textarea::new(state).appearance(false).readonly(readonly))
}

fn muted(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .mt(px(10.))
        .text_color(theme::description_foreground())
        .line_height(relative(1.5))
        .child(text.into())
}

impl Focusable for CheatConverter {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CheatConverter {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (ids, current) = self.consoles(cx);
        let page = div()
            .id("cheat-converter")
            .size_full()
            .overflow_y_scroll()
            .bg(theme::editor_bg());
        if ids.is_empty() {
            return page.child(
                div()
                    .max_w(px(760.))
                    .mx_auto()
                    .px(px(32.))
                    .pt(px(32.))
                    .child(div().text_size(px(26.)).child("Convert Cheat Codes"))
                    .child(muted("No console pack with cheat formats is enabled (the PS2 pack brings Action Replay, CodeBreaker and GameShark's). Enable one in the Consoles view.")),
            );
        }
        let list = self.formats(cx);
        let (from, to) = self.ends(&list);
        let text_empty = self.input.read(cx).value().trim().is_empty();
        let output = self.result.clone().unwrap_or_default();

        // ── Title and console ──
        let weak = cx.entity().downgrade();
        let console_menu = {
            let ids = ids.clone();
            let current = current.clone();
            Button::new("cc-console")
                .label(console_name(&current))
                .dropdown_caret(true)
                .xsmall()
                .dropdown_menu(move |mut menu, _, _| {
                    for id in &ids {
                        let weak = weak.clone();
                        let chosen = id.clone();
                        menu = menu.item(
                            PopupMenuItem::new(console_name(id))
                                .checked(*id == current)
                                .on_click(move |_, window, cx| {
                                    let chosen = chosen.clone();
                                    let _ = weak.update(cx, |this, cx| {
                                        this.set_console(chosen, window, cx)
                                    });
                                }),
                        );
                    }
                    menu
                })
        };
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .mb(px(4.))
            .child(
                div()
                    .flex_1()
                    .text_size(px(26.))
                    .child("Convert Cheat Codes"),
            )
            .child(console_menu);

        // ── Options ──
        let options = formats::options(&[from.as_ref(), to.as_ref()]);
        let option_row = (!options.is_empty()).then(|| self.option_row(&options, window, cx));

        // ── From ──
        let weak = cx.entity().downgrade();
        let from_label: SharedString = if self.from.is_empty() {
            match self.detected {
                Some(d) => format!("Auto-detect: {}", d.name).into(),
                None => "Auto-detect".into(),
            }
        } else {
            from.map(|f| f.name).unwrap_or("Auto-detect").into()
        };
        let from_menu = {
            let list = list.clone();
            let chosen = self.from.clone();
            let detected = self.detected;
            Button::new("cc-from")
                .label(from_label)
                .dropdown_caret(true)
                .xsmall()
                .dropdown_menu(move |mut menu, _, _| {
                    let auto: SharedString = match (chosen.is_empty(), detected) {
                        (true, Some(d)) => format!("Auto-detect: {}", d.name).into(),
                        _ => "Auto-detect".into(),
                    };
                    let entries = std::iter::once((String::new(), auto))
                        .chain(list.iter().map(|f| (f.id.to_owned(), f.name.into())));
                    for (id, name) in entries {
                        let weak = weak.clone();
                        let checked = id == chosen;
                        menu = menu.item(PopupMenuItem::new(name).checked(checked).on_click(
                            move |_, window, cx| {
                                let id = id.clone();
                                let _ = weak.update(cx, |this, cx| {
                                    this.from = id;
                                    this.convert(window, cx);
                                });
                            },
                        ));
                    }
                    menu
                })
        };
        let from_pane = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                bar()
                    .child("From")
                    .child(
                        parts::action_button("cc-clear", icons::CLEAR_ALL)
                            .when(text_empty, |d| d.opacity(0.4))
                            .tooltip(tip("Clear"))
                            .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx))),
                    )
                    .child(from_menu),
            )
            .child(text_box(&self.input, false));

        // ── To ──
        let weak = cx.entity().downgrade();
        let to_menu = {
            let list = list.clone();
            let chosen = to.map(|t| t.id).unwrap_or_default();
            Button::new("cc-to")
                .label(to.map(|t| t.name).unwrap_or(""))
                .dropdown_caret(true)
                .xsmall()
                .dropdown_menu(move |mut menu, _, _| {
                    for f in &list {
                        let weak = weak.clone();
                        let id = f.id;
                        menu =
                            menu.item(PopupMenuItem::new(f.name).checked(id == chosen).on_click(
                                move |_, window, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.to = id.to_owned();
                                        this.convert(window, cx);
                                    });
                                },
                            ));
                    }
                    menu
                })
        };
        let has_output = !output.is_empty();
        let button = |id: &'static str, glyph, label: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(8.))
                .py(px(3.))
                .rounded(px(2.))
                .bg(theme::input_bg())
                .when(has_output, |d| {
                    d.cursor_pointer().hover(|s| s.bg(theme::dropdown_border()))
                })
                .when(!has_output, |d| d.opacity(0.4))
                .child(icon(glyph, px(14.)))
                .child(label)
        };
        let copy_text = output.clone();
        let open_text = output.clone();
        let to_pane = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                bar()
                    .child("To")
                    .child(to_menu)
                    .child(div().flex_1())
                    .child(
                        button(
                            "cc-copy",
                            icons::COPY,
                            if self.copied { "Copied" } else { "Copy" },
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !copy_text.is_empty() {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                                this.copied = true;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        button("cc-open", icons::GO_TO_FILE, "Open in Editor")
                            .tooltip(tip("Open the result in a new editor tab"))
                            .on_click(move |_, window, cx| {
                                if !open_text.is_empty() {
                                    commands::execute_with(
                                        "workbench.action.files.newUntitledFile",
                                        Some(open_text.clone().into()),
                                        window,
                                        cx,
                                    );
                                }
                            }),
                    ),
            )
            .child(text_box(&self.output, true));

        let can_swap = has_output && from.is_some();
        let swap = div().flex().items_center().child(
            parts::action_button("cc-swap", icons::ARROW_SWAP)
                .when(!can_swap, |d| d.opacity(0.4))
                .tooltip(tip("Swap: convert the result back"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if can_swap {
                        this.swap(window, cx)
                    }
                })),
        );

        let mut inner = div()
            .max_w(px(980.))
            .mx_auto()
            .px(px(32.))
            .pt(px(32.))
            .pb(px(48.))
            .child(title)
            .children(option_row)
            .child(
                div()
                    .flex()
                    .items_stretch()
                    .gap(px(8.))
                    .mt(px(12.))
                    .child(from_pane)
                    .child(swap)
                    .child(to_pane),
            );
        if let Err(e) = &self.result {
            inner = inner.child(
                div()
                    .mt(px(10.))
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(4.))
                    .bg(gpui_kit::rgba(0xf851_4914))
                    .text_size(px(12.))
                    .text_color(rgb(0xf48771))
                    .child(icon(icons::ERROR, px(14.)).text_color(rgb(0xf48771)))
                    .child(div().flex_1().child(e.clone())),
            );
        }
        if !text_empty && from.is_none() {
            inner = inner.child(muted(
                "The format was not recognised: choose it under From.",
            ));
        }
        if let Some(f) = from.filter(|f| !f.description.is_empty()) {
            inner = inner.child(muted(format!("{}: {}", f.name, f.description)));
        }
        if let Some(t) = to.filter(|t| !t.description.is_empty() && Some(*t) != from) {
            inner = inner.child(muted(format!("{}: {}", t.name, t.description)));
        }
        page.child(inner)
    }
}
