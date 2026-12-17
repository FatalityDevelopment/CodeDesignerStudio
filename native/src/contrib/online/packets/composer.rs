//! The Packet Viewer's composer (`web/src/contrib/network/composer.tsx`), as Code Designer's: take a captured frame
//! (or pasted hex), build a message from the catalog into it (encrypted with a session key if you like), see how it
//! dissects, and put it on the wire: to the console as if a server sent it, or out from the console.

use std::collections::HashMap;

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};
use serde_json::json;

use super::{
    capture::{self, Packet, Source},
    compose::{self, APP_RECORDS, CatalogEntry, KINDS, Kind},
    dissect::hx,
    knowledge,
    pcap::Direction,
};
use crate::{
    base::{
        icons::{self, icon},
        storage,
    },
    theme,
    workbench::parts,
};

const SETTINGS_KEY: &str = "network.composer";

fn border() -> gpui_kit::Rgba {
    rgba(0xffffff1a)
}

/// The record a message goes in by default: game data relayed to players, lobby messages to or from the server.
fn default_record(kind: Kind, direction: Direction) -> u8 {
    let game = matches!(kind, Kind::Game | Kind::Dme);
    match (game, direction) {
        (true, Direction::Tx) => 0x02,
        (true, Direction::Rx) => 0x03,
        (false, Direction::Tx) => 0x0b,
        (false, Direction::Rx) => 0x0a,
    }
}

fn hint(f: &compose::CatalogField) -> String {
    let size = if f.kind == "cstr" || f.kind == "hex" {
        "the rest".to_owned()
    } else {
        format!("{} B", f.length)
    };
    format!(
        "{} @{}, {size}{}{}",
        f.kind,
        f.offset,
        f.auto
            .as_ref()
            .map(|a| format!(", auto: {a}"))
            .unwrap_or_default(),
        if f.optional { ", optional" } else { "" }
    )
}

pub struct Composer {
    /// The packet selected in the viewer, and where the capture comes from.
    pub selected: Option<Packet>,
    pub source: Source,
    direction: Direction,
    fix: bool,
    kind: Kind,
    frame: Entity<TextareaState>,
    search: Entity<InputState>,
    /// The message picked (its index in the catalog), and a field per value.
    entry: Option<usize>,
    fields: Vec<(String, Entity<InputState>)>,
    payload: Entity<InputState>,
    record: u8,
    target: Entity<InputState>,
    key: Option<usize>,
    repeat: Entity<InputState>,
    interval: Entity<InputState>,
    sending: bool,
    log: Vec<(String, bool, String)>,
    catalog: Vec<CatalogEntry>,
    _subscriptions: Vec<Subscription>,
}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = storage::get(SETTINGS_KEY).unwrap_or_default();
        let direction = if saved["direction"].as_str() == Some("tx") {
            Direction::Tx
        } else {
            Direction::Rx
        };
        let kind = KINDS
            .iter()
            .find(|(_, n)| Some(*n) == saved["protocol"].as_str())
            .map(|(k, _)| *k)
            .unwrap_or(Kind::Game);
        let input =
            |placeholder: &str, value: &str, window: &mut Window, cx: &mut Context<Self>| {
                let (p, v) = (placeholder.to_owned(), value.to_owned());
                cx.new(|cx| InputState::new(window, cx).placeholder(p).default_value(v))
            };
        let frame = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 12)
                .placeholder("Select a packet and Load selected, or paste an Ethernet frame as hex")
        });
        let search = input("Search messages", "", window, cx);
        let payload = input("hex, after the fields", "", window, cx);
        let target = input("0", "0", window, cx);
        let repeat = input("1", "1", window, cx);
        let interval = input("250", "250", window, cx);
        let mut subs = Vec::new();
        for e in [&search, &payload, &target, &repeat, &interval] {
            subs.push(cx.subscribe(e, |_, _, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
        subs.push(cx.subscribe(&frame, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        }));
        let catalog = knowledge::knowledge(cx)
            .protocols
            .first()
            .map(compose::catalog)
            .unwrap_or_default();
        Self {
            selected: None,
            source: Source::Emulator,
            direction,
            fix: saved["fix"].as_bool().unwrap_or(true),
            kind,
            frame,
            search,
            entry: None,
            fields: Vec::new(),
            payload,
            record: default_record(kind, direction),
            target,
            key: None,
            repeat,
            interval,
            sending: false,
            log: Vec::new(),
            catalog,
            _subscriptions: subs,
        }
    }

    fn save(&self) {
        storage::set(
            SETTINGS_KEY,
            json!({
                "direction": if self.direction == Direction::Tx { "tx" } else { "rx" },
                "fix": self.fix,
                "protocol": KINDS.iter().find(|(k, _)| *k == self.kind).map(|(_, n)| *n).unwrap_or("Game"),
            }),
        );
    }

    fn add_log(&mut self, ok: bool, text: String) {
        let time = crate::platform::output::timestamp();
        self.log.insert(0, (time[..8].to_owned(), ok, text));
        self.log.truncate(30);
    }

    fn frame_bytes(&self, cx: &App) -> Option<Result<Vec<u8>, String>> {
        let text = self.frame.read(cx).value().trim().to_owned();
        (!text.is_empty()).then(|| compose::parse_hex(&text))
    }

    fn set_direction(&mut self, direction: Direction) {
        self.direction = direction;
        self.record = default_record(self.kind, direction);
        self.save();
    }

    fn pick(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.entry = Some(index);
        self.fields = self.catalog[index]
            .fields
            .iter()
            .map(|f| {
                let placeholder = if f.options.is_empty() {
                    hint(f)
                } else {
                    format!(
                        "{} (or its value)",
                        f.options.first().cloned().unwrap_or_default()
                    )
                };
                let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                (f.name.clone(), state)
            })
            .collect();
        self.payload.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn load_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.selected else { return };
        let (text, direction) = (compose::to_hex(&p.frame.data), p.frame.direction);
        self.frame.update(cx, |s, cx| s.set_value(text, window, cx));
        self.set_direction(direction);
        cx.notify();
    }

    fn put_in_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(index), Some(Ok(frame))) = (self.entry, self.frame_bytes(cx)) else {
            return;
        };
        let entry = self.catalog[index].clone();
        let mut values: HashMap<String, String> = self
            .fields
            .iter()
            .map(|(n, s)| (n.clone(), s.read(cx).value().to_string()))
            .collect();
        values.insert("Payload".into(), self.payload.read(cx).value().to_string());
        let key = self.key.and_then(|k| {
            capture::state(cx)
                .and_then(|s| s.keys.get(k))
                .and_then(|k| capture::parse_key(&k.hex))
        });
        let target: u16 = self.target.read(cx).value().trim().parse().unwrap_or(0);
        let built = compose::encode_message(&entry, &values).and_then(|message| {
            let payload = if entry.kind == Kind::Scert {
                compose::wrap_scert(entry.id, &message, 0, key.as_deref(), 3)?
            } else {
                let t = if matches!(self.record, 0x03 | 0x04) {
                    target
                } else {
                    0
                };
                compose::wrap_scert(self.record, &message, t, key.as_deref(), 3)?
            };
            Ok((compose::replace_payload(&frame, &payload)?, payload.len()))
        });
        match built {
            Ok((frame, n)) => {
                self.frame
                    .update(cx, |s, cx| s.set_value(compose::to_hex(&frame), window, cx));
                self.add_log(
                    true,
                    format!(
                        "Built {} ({n} bytes{}) into the frame.",
                        entry.name,
                        if key.is_some() { ", encrypted" } else { "" }
                    ),
                );
            }
            Err(e) => self.add_log(false, e),
        }
        cx.notify();
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        let Some(Ok(frame)) = self.frame_bytes(cx) else {
            return;
        };
        if frame.len() < 14 || self.sending {
            return;
        }
        let frame = if self.fix {
            compose::fix_frame(frame)
        } else {
            frame
        };
        let repeat: usize = self
            .repeat
            .read(cx)
            .value()
            .trim()
            .parse::<usize>()
            .unwrap_or(1)
            .clamp(1, 1000);
        let interval: u64 = self
            .interval
            .read(cx)
            .value()
            .trim()
            .parse::<u64>()
            .unwrap_or(250)
            .min(60_000);
        self.sending = true;
        cx.notify();
        let (source, direction) = (self.source.clone(), self.direction);
        cx.spawn(async move |this, cx| {
            for i in 0..repeat {
                if i > 0 && interval > 0 {
                    cx.background_executor().timer(std::time::Duration::from_millis(interval)).await;
                }
                let (tx, rx) = futures::channel::oneshot::channel();
                let f = frame.clone();
                let s = source.clone();
                cx.update(|cx| capture::inject(s, f, direction, cx, move |r, _| drop(tx.send(r))));
                let result = rx.await.unwrap_or_else(|_| Err("The send was dropped.".into()));
                let ok = matches!(result, Ok(true));
                let alive = this.update(cx, |this, cx| {
                    let what = if direction == Direction::Rx { "Injected to the console" } else { "Sent from the console" };
                    let prefix = if repeat > 1 { format!("[{}/{repeat}] ", i + 1) } else { String::new() };
                    let text = match &result {
                        Ok(true) => format!("{prefix}{what}: {} bytes.", frame.len()),
                        Ok(false) => format!("{prefix}The adapter refused the frame (no adapter, or its queue is full)."),
                        Err(e) => format!("{prefix}{e}"),
                    };
                    this.add_log(ok, text);
                    cx.notify();
                });
                if alive.is_err() || !ok {
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.sending = false;
                cx.notify();
            });
        })
        .detach();
    }
}

fn seg(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    on: bool,
    first: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id.into())
        .px(px(8.))
        .py(px(2.))
        .cursor_pointer()
        .when(!first, |d| d.border_l_1().border_color(border()))
        .when(on, |d| {
            d.bg(theme::button_bg()).text_color(theme::button_fg())
        })
        .when(!on, |d| d.hover(|s| s.bg(theme::toolbar_hover())))
        .child(label.into())
}

fn group() -> gpui_kit::Div {
    div()
        .flex()
        .flex_wrap()
        .rounded(px(3.))
        .border_1()
        .border_color(border())
        .overflow_hidden()
}

fn label(text: &'static str) -> AnyElement {
    div()
        .text_size(px(11.))
        .text_color(theme::description_foreground())
        .child(text)
        .into_any_element()
}

fn note(text: impl Into<SharedString>, error: bool) -> AnyElement {
    div()
        .text_size(px(11.5))
        .line_height(px(16.))
        .text_color(if error {
            rgb(0xf48771)
        } else {
            theme::description_foreground()
        })
        .child(text.into())
        .into_any_element()
}

impl Render for Composer {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = self.frame_bytes(cx);
        let bytes = frame.as_ref().and_then(|f| f.as_ref().ok()).cloned();
        let hex_error = matches!(frame, Some(Err(_)));
        let preview = bytes.as_ref().filter(|b| b.len() >= 14).map(|b| {
            capture::dissect_frame(
                &if self.fix {
                    compose::fix_frame(b.clone())
                } else {
                    b.clone()
                },
                cx,
            )
        });
        let template = bytes
            .as_ref()
            .and_then(|b| compose::locate_payload(b))
            .is_some();
        let query = self.search.read(cx).value().trim().to_lowercase();
        let q = query.trim_start_matches("0x").to_owned();
        let entries: Vec<(usize, &CatalogEntry)> = self
            .catalog
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.kind == self.kind
                    && (q.is_empty()
                        || e.name.to_lowercase().contains(&q)
                        || hx(e.id as u64, 2).to_lowercase() == q)
            })
            .collect();
        let keys: Vec<(String, bool)> = capture::state(cx)
            .map(|s| {
                s.keys
                    .iter()
                    .enumerate()
                    .map(|(i, k)| {
                        (
                            if k.name.is_empty() {
                                format!("Key {}", i + 1)
                            } else {
                                k.name.clone()
                            },
                            capture::parse_key(&k.hex).is_some(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let can_send = bytes.as_ref().is_some_and(|b| b.len() >= 14) && !self.sending;

        let mut body = div()
            .id("pv-composer-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(6.));
        // Direction and checksums.
        body = body.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .child(
                    group()
                        .child(seg("pv-c-rx", "To console", self.direction == Direction::Rx, true)
                            .tooltip(|w, cx| Tooltip::new("The frame arrives at the console, as if a server sent it").build(w, cx))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| { this.set_direction(Direction::Rx); cx.notify(); })))
                        .child(seg("pv-c-tx", "From console", self.direction == Direction::Tx, false)
                            .tooltip(|w, cx| Tooltip::new("The frame leaves through the adapter, as if the console sent it").build(w, cx))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| { this.set_direction(Direction::Tx); cx.notify(); }))),
                )
                .child(
                    div()
                        .id("pv-c-fix")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .cursor_pointer()
                        .child(div().size(px(14.)).rounded(px(3.)).border_1().border_color(theme::input_border()).bg(theme::input_bg()).flex().items_center().justify_center().when(self.fix, |d| d.child(icon(icons::CHECK, px(12.)))))
                        .child("Fix checksums")
                        .tooltip(|w, cx| Tooltip::new("Recompute the IPv4 length and checksum and the TCP/UDP length and checksum before sending").build(w, cx))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| { this.fix = !this.fix; this.save(); cx.notify(); })),
                ),
        );
        body = body
            .child(label("Frame (hex)"))
            .child(
                div()
                    .rounded(px(2.))
                    .border_1()
                    .border_color(if hex_error {
                        rgb(0xf48771)
                    } else {
                        theme::input_border()
                    })
                    .bg(theme::input_bg())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.5))
                    .child(Textarea::new(&self.frame).appearance(false)),
            )
            .when(hex_error, |d| {
                d.child(note(
                    "Not hex: an odd number of digits, or a character that is not a hex digit.",
                    true,
                ))
            });
        if let Some(p) = &preview {
            body = body.child(
                div()
                    .p(px(6.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(border())
                    .text_size(px(11.5))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(p.summary.protocol.clone())
                            .when(!p.summary.server.is_empty(), |d| {
                                d.child(format!("[{}]", p.summary.server))
                            })
                            .child(p.summary.info.clone()),
                    )
                    .child(div().mt(px(4.)).flex().flex_wrap().gap(px(4.)).children(
                        p.layers.iter().map(|l| {
                            div()
                                .px(px(6.))
                                .rounded(px(3.))
                                .border_1()
                                .border_l_3()
                                .border_color(rgb(l.color))
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.5))
                                .child(l.label.clone())
                        }),
                    )),
            );
        }
        if bytes.as_ref().is_some_and(|b| b.len() >= 34 && b[23] == 6) {
            body = body.child(note("TCP: the frame goes out with its own sequence numbers; a stack that already saw them drops it as a duplicate.", false));
        }
        // Build a message.
        body = body.child(
            div()
                .mt(px(4.))
                .flex()
                .gap(px(6.))
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child("Build a message"),
                )
                .child(
                    div()
                        .text_color(theme::description_foreground())
                        .child(format!("{} messages", self.catalog.len())),
                ),
        );
        let mut kinds = group();
        for (i, (k, name)) in KINDS.iter().enumerate() {
            let k = *k;
            kinds = kinds.child(
                seg(
                    SharedString::from(format!("pv-c-kind-{name}")),
                    *name,
                    self.kind == k,
                    i == 0,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.kind = k;
                    this.entry = None;
                    this.fields.clear();
                    this.record = default_record(k, this.direction);
                    this.save();
                    cx.notify();
                })),
            );
        }
        body = body
            .child(kinds)
            .child(Input::new(&self.search).small().cleanable(true));
        body = body.child(
            div()
                .id("pv-c-list")
                .h(px(140.))
                .overflow_y_scroll()
                .rounded(px(2.))
                .border_1()
                .border_color(theme::input_border())
                .bg(theme::input_bg())
                .font_family(theme::MONO_FONT)
                .text_size(px(11.5))
                .children(entries.iter().map(|(i, e)| {
                    let i = *i;
                    let on = self.entry == Some(i);
                    div()
                        .id(SharedString::from(format!("pv-c-msg-{i}")))
                        .px(px(6.))
                        .cursor_pointer()
                        .whitespace_nowrap()
                        .when(on, |d| d.bg(rgb(0x04395e)).text_color(rgb(0xffffff)))
                        .when(!on, |d| d.hover(|s| s.bg(theme::list_hover())))
                        .child(format!("0x{}  {}", hx(e.id as u64, 2), e.name))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.pick(i, window, cx)
                        }))
                })),
        );
        if let Some(entry) = self.entry.map(|i| self.catalog[i].clone()) {
            if !entry.description.is_empty() {
                body = body.child(note(entry.description.clone(), false));
            }
            let mut form = div().flex().flex_col().gap(px(3.));
            for (f, (_, state)) in entry.fields.iter().zip(&self.fields) {
                let tip = if f.options.is_empty() {
                    hint(f)
                } else {
                    format!("{}\n{}", hint(f), f.options.join("\n"))
                };
                form = form.child(
                    div()
                        .id(SharedString::from(format!("pv-c-f-{}", f.name)))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(11.5))
                        .child(
                            div()
                                .w(px(120.))
                                .flex_none()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(f.name.clone()),
                        )
                        .child(div().flex_1().min_w_0().child(Input::new(state).small()))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                );
            }
            form = form.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.5))
                    .child(div().w(px(120.)).flex_none().child("Payload"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.payload).small()),
                    ),
            );
            body = body.child(form);
            if entry.kind != Kind::Scert {
                let mut records = group();
                for (i, (id, name)) in APP_RECORDS.iter().enumerate() {
                    let id = *id;
                    records = records.child(
                        seg(
                            SharedString::from(format!("pv-c-rec-{id}")),
                            name.trim_start_matches("CLIENT_"),
                            self.record == id,
                            i == 0,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.record = id;
                                cx.notify();
                            },
                        )),
                    );
                }
                body = body.child(label("Record")).child(records).when(
                    matches!(self.record, 0x03 | 0x04),
                    |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(label("Player index"))
                                .child(div().w(px(64.)).child(Input::new(&self.target).small())),
                        )
                    },
                );
            }
            let mut encrypt = group().child(
                seg("pv-c-key-none", "No (plaintext)", self.key.is_none(), true).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.key = None;
                        cx.notify();
                    }),
                ),
            );
            for (i, (name, valid)) in keys.iter().enumerate() {
                let name = name.clone();
                encrypt = encrypt.child(
                    seg(
                        SharedString::from(format!("pv-c-key-{i}")),
                        name,
                        self.key == Some(i),
                        false,
                    )
                    .when(!*valid, |d| d.opacity(0.5))
                    .when(*valid, |d| {
                        d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.key = Some(i);
                            cx.notify();
                        }))
                    }),
                );
            }
            body = body.child(label("Encrypt")).child(encrypt).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        parts::primary_button("pv-c-put", "Put in frame")
                            .when(!template, |d| d.opacity(0.5))
                            .when(template, |d| {
                                d.cursor_pointer().on_click(cx.listener(
                                    |this, _: &ClickEvent, window, cx| {
                                        this.put_in_frame(window, cx)
                                    },
                                ))
                            })
                            .tooltip(move |w, cx| {
                                Tooltip::new(if template {
                                    "Encode the message and make it the frame's TCP/UDP payload"
                                } else {
                                    "Load a TCP or UDP packet first: its headers are the template"
                                })
                                .build(w, cx)
                            }),
                    )
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child("Replaces the frame's payload with one SCERT record."),
                    ),
            );
        }

        let size = bytes
            .as_ref()
            .map(|b| format!("{} bytes", b.len()))
            .unwrap_or_default();
        let has_selected = self.selected.is_some();
        div()
            .w(px(380.))
            .flex_none()
            .flex()
            .flex_col()
            .min_h_0()
            .border_l_1()
            .border_color(border())
            .bg(theme::side_bar_bg())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(border())
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_size(px(11.))
                            .child("COMPOSER"),
                    )
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child(size),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("pv-c-load")
                            .px(px(8.))
                            .py(px(2.))
                            .rounded(px(2.))
                            .bg(rgb(0x3a3d41))
                            .when(!has_selected, |d| d.opacity(0.5))
                            .when(has_selected, |d| {
                                d.cursor_pointer().hover(|s| s.bg(rgb(0x45494e))).on_click(
                                    cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.load_selected(window, cx)
                                    }),
                                )
                            })
                            .child("Load selected")
                            .tooltip(|w, cx| {
                                Tooltip::new("Copy the selected packet into the composer")
                                    .build(w, cx)
                            }),
                    ),
            )
            .child(body)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(6.))
                    .border_t_1()
                    .border_color(border())
                    .child(div().text_color(theme::description_foreground()).child("×"))
                    .child(div().w(px(56.)).child(Input::new(&self.repeat).small()))
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child("every"),
                    )
                    .child(div().w(px(64.)).child(Input::new(&self.interval).small()))
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child("ms"),
                    )
                    .child(div().flex_1())
                    .child(
                        parts::primary_button(
                            "pv-c-send",
                            if self.sending {
                                "Sending..."
                            } else if self.direction == Direction::Rx {
                                "Inject to console"
                            } else {
                                "Send from console"
                            },
                        )
                        .items_center()
                        .when(!can_send, |d| d.opacity(0.5))
                        .when(can_send, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.send(cx)))
                        }),
                    ),
            )
            .when(!self.log.is_empty(), |d| {
                d.child(
                    div()
                        .id("pv-c-log")
                        .max_h(px(120.))
                        .overflow_y_scroll()
                        .px(px(8.))
                        .py(px(4.))
                        .border_t_1()
                        .border_color(border())
                        .text_size(px(11.))
                        .children(self.log.iter().map(|(time, ok, text)| {
                            div()
                                .flex()
                                .gap(px(4.))
                                .when(!ok, |d| d.text_color(rgb(0xf48771)))
                                .child(
                                    div()
                                        .text_color(theme::description_foreground())
                                        .child(time.clone()),
                                )
                                .child(text.clone())
                        })),
                )
            })
    }
}

/// The composer's view, made once for a viewer.
pub fn create(window: &mut Window, cx: &mut App) -> Entity<Composer> {
    cx.new(|cx| Composer::new(window, cx))
}
