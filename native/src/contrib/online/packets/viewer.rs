//! The Packet Viewer (`web/src/contrib/network/packetViewer.tsx`), as Code Designer's: capture the emulator's network
//! adapter or a game's online server (or open a .pcap), then read each packet as a table row, a layer tree and its
//! bytes. What makes it Code Designer's is what the dissector knows from the console pack: DNAS's TLS exchange and
//! the Medius servers (SCERT records, Medius lobby messages, DME and the game's own data), each layer saying what it
//! is for, and the online flow (DNS, DNAS, MUIS, MAS, MLS, DME) the packet belongs to.

use std::collections::{BTreeSet, HashMap, HashSet};

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, Rgba, ScrollStrategy,
    SharedString, StatefulInteractiveElement, Styled, Subscription, UniformListScrollHandle,
    Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba, uniform_list,
};
use serde_json::{Value, json};

use super::{
    capture::{self, Packet, SessionKey, Source},
    dissect::{Layer, hx, is_noise},
    knowledge,
    pcap::Direction,
};
use crate::{
    base::{
        icons::{self, Glyph, icon},
        storage,
    },
    contrib::{console::cdp::ps2pb, online::service},
    platform::{
        contributions::{EditorInput, EditorInstance},
        dialogs::{self, FileType},
        output,
    },
    theme,
    workbench::{self, parts},
};

pub const PACKET_VIEWER: &str = "network.packetViewer";
const SETTINGS_KEY: &str = "network.packetViewer";
const ROW: f32 = 20.;

pub fn input() -> EditorInput {
    EditorInput {
        type_id: PACKET_VIEWER,
        resource: "network-packets".into(),
        title: "Packet Viewer".into(),
        icon: icons::RADIO_TOWER,
        description: None,
    }
}

pub fn show(window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(input(), true, window, cx);
}

pub fn create(window: &mut Window, cx: &mut App) -> EditorInstance {
    let view = cx.new(|cx| PacketViewer::new(window, cx));
    EditorInstance::new(view)
}

/// Words that all match somewhere in the row (No., direction, server, addresses, protocol, info, message names).
fn matches(p: &Packet, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let s = &p.dissection.summary;
    let text = format!(
        "{} {} {} {} {} {} {} {}",
        p.no,
        if p.frame.direction == Direction::Tx {
            "tx"
        } else {
            "rx"
        },
        s.server,
        s.source,
        s.destination,
        s.protocol,
        s.info,
        s.messages.join(" ")
    )
    .to_lowercase();
    words.iter().all(|w| text.contains(w.as_str()))
}

/// The protocol column's colour (`.p-*`).
fn protocol_colour(protocol: &str) -> Option<Rgba> {
    Some(rgb(match protocol {
        "Medius" | "DME" => 0xff9580,
        "Game" => 0xf2c55c,
        "SCERT" => 0xc792ea,
        "TLS" => 0x7ec699,
        "DNS" | "DHCP" => 0x9cdcfe,
        _ => return None,
    }))
}

fn border() -> Rgba {
    rgba(0xffffff1a)
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    None,
    Keys,
    Composer,
}

/// The capture filters a source offers (`.pv` capture filter): none, a protocol, a port, an address.
#[derive(Clone, Copy, PartialEq)]
enum FilterKind {
    None,
    Protocol,
    Port,
    Ip,
}

const FILTER_PROTOCOLS: [(ps2pb::NetProtocol, &str); 6] = [
    (ps2pb::NetProtocol::NetTcp, "TCP"),
    (ps2pb::NetProtocol::NetUdp, "UDP"),
    (ps2pb::NetProtocol::NetIcmp, "ICMP"),
    (ps2pb::NetProtocol::NetArp, "ARP"),
    (ps2pb::NetProtocol::NetDns, "DNS"),
    (ps2pb::NetProtocol::NetDhcp, "DHCP"),
];

pub struct PacketViewer {
    focus: FocusHandle,
    search: Entity<InputState>,
    keys: Entity<TextareaState>,
    /// Capture direction: NET_BOTH, NET_TX, NET_RX.
    direction: i32,
    protocol: String,
    hide_noise: bool,
    follow: bool,
    /// The flow step shown ("" for all).
    server: String,
    /// The capture source picked (None: the emulator).
    source: Option<String>,
    selected: Option<u64>,
    layer: Option<usize>,
    closed: HashSet<usize>,
    side: Side,
    composer: Option<Entity<super::composer::Composer>>,
    filter_kind: FilterKind,
    filter_protocol: ps2pb::NetProtocol,
    filter_value: Entity<InputState>,
    scroll: UniformListScrollHandle,
    seen: usize,
    _subscriptions: Vec<Subscription>,
}

impl PacketViewer {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = storage::get(SETTINGS_KEY).unwrap_or(Value::Null);
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filter: words match any column (MLS AccountLogin)")
                .default_value(saved["filter"].as_str().unwrap_or("").to_owned())
        });
        let keys_text = capture::state(cx)
            .map(|s| {
                s.keys
                    .iter()
                    .map(|k| {
                        if k.name.is_empty() {
                            k.hex.clone()
                        } else {
                            format!("{}: {}", k.name, k.hex)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let keys = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(6, 14)
                .placeholder("MAS: 3A 9F 00 … (64 bytes)")
                .default_value(keys_text)
        });
        let subs = vec![
            cx.subscribe(&search, |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    this.save(cx);
                    cx.notify();
                }
            }),
            cx.subscribe(&keys, |_, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        let filter_value =
            cx.new(|cx| InputState::new(window, cx).placeholder("Port or IPv4 address"));
        let direction = match saved["direction"].as_str() {
            Some("NET_TX") => 1,
            Some("NET_RX") => 2,
            _ => 0,
        };
        let source = saved["source"]
            .as_str()
            .map(str::to_owned)
            .filter(|s| !s.is_empty());
        capture::refresh_status(
            source
                .clone()
                .map(Source::Server)
                .unwrap_or(Source::Emulator),
            cx,
        );
        Self {
            focus: cx.focus_handle(),
            search,
            keys,
            direction,
            protocol: saved["protocol"].as_str().unwrap_or("").to_owned(),
            hide_noise: saved["hideNoise"].as_bool().unwrap_or(false),
            follow: saved["follow"].as_bool().unwrap_or(true),
            server: String::new(),
            source,
            selected: None,
            layer: None,
            closed: HashSet::new(),
            side: match saved["side"].as_str() {
                Some("keys") => Side::Keys,
                Some("composer") => Side::Composer,
                _ => Side::None,
            },
            composer: None,
            filter_kind: FilterKind::None,
            filter_protocol: ps2pb::NetProtocol::NetTcp,
            filter_value,
            scroll: UniformListScrollHandle::new(),
            seen: 0,
            _subscriptions: subs,
        }
    }

    fn save(&self, cx: &App) {
        let direction = ["NET_BOTH", "NET_TX", "NET_RX"][self.direction.clamp(0, 2) as usize];
        storage::set(
            SETTINGS_KEY,
            json!({
                "direction": direction,
                "filter": self.search.read(cx).value().to_string(),
                "protocol": self.protocol,
                "hideNoise": self.hide_noise,
                "follow": self.follow,
                "source": self.source.clone().unwrap_or_default(),
                "side": match self.side {
                    Side::Keys => "keys",
                    Side::Composer => "composer",
                    Side::None => "",
                },
            }),
        );
    }

    fn source(&self) -> Source {
        self.source
            .clone()
            .map(Source::Server)
            .unwrap_or(Source::Emulator)
    }

    fn select(&mut self, p: &Packet, cx: &mut Context<Self>) {
        self.selected = Some(p.no);
        // Start on the innermost layer: the message, not the Ethernet header.
        let layers = &p.dissection.layers;
        self.layer = layers.len().checked_sub(1);
        // The message layers open, the headers around them (Ethernet, IP, TCP/UDP) closed.
        let first_open = layers
            .iter()
            .enumerate()
            .position(|(i, l)| {
                i > 0
                    && !["Internet Protocol", "Transmission Control", "User Datagram"]
                        .iter()
                        .any(|h| l.label.starts_with(h))
            })
            .unwrap_or(0);
        self.closed = (0..first_open).collect();
        cx.notify();
    }

    fn visible(&self, cx: &App) -> Vec<Packet> {
        let words: Vec<String> = self
            .search
            .read(cx)
            .value()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        capture::state(cx)
            .map(|s| {
                s.packets
                    .iter()
                    .filter(|p| {
                        let s = &p.dissection.summary;
                        (self.protocol.is_empty() || s.protocol == self.protocol)
                            && (self.server.is_empty() || s.server == self.server)
                            && (!self.hide_noise || !is_noise(&s.info))
                            && matches(p, &words)
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let types = [FileType::new(
            "Packet captures",
            &["pcapng", "pcap", "cap", "ntar"],
        )];
        let answer = dialogs::open_file(window, cx, "Open a packet capture", &types);
        cx.spawn(async move |this, cx| {
            let Some(path) = answer.await else {
                return;
            };
            let opened = cx.update(|cx| capture::open_file(path.clone(), cx)).await;
            cx.update(|cx| match opened {
                Ok(n) => output::log(
                    cx,
                    format!(
                        "Opened {n} packet{} from {}.",
                        if n == 1 { "" } else { "s" },
                        path.display()
                    ),
                ),
                Err(e) => output::log(
                    cx,
                    format!("[error] Could not open {}: {e}", path.display()),
                ),
            });
            let _ = this.update(cx, |this, cx| {
                this.selected = None;
                cx.notify();
            });
        })
        .detach();
    }

    fn save_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let frames: Vec<_> = self.visible(cx).into_iter().map(|p| p.frame).collect();
        let types = [
            FileType::new("Wireshark capture", &["pcapng"]),
            FileType::new("Older capture", &["pcap"]),
        ];
        let answer = dialogs::save_file(
            window,
            cx,
            "Save the packets shown",
            &dirs_home(),
            "capture",
            &types,
        );
        cx.spawn(async move |_, cx| {
            let Some(path) = answer.await else {
                return;
            };
            let count = frames.len();
            let file = path.clone();
            let saved = cx
                .background_executor()
                .spawn(async move { capture::save_file(&file, &frames) })
                .await;
            let line = match saved {
                Ok(()) => format!(
                    "Saved {count} packet{} to {}.",
                    if count == 1 { "" } else { "s" },
                    path.display()
                ),
                Err(e) => format!("[error] Could not save the capture: {e}"),
            };
            cx.update(|cx| output::log(cx, line));
        })
        .detach();
    }

    fn on_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if !matches!(key, "down" | "up" | "home" | "end") {
            return;
        }
        let visible = self.visible(cx);
        if visible.is_empty() {
            return;
        }
        let at = self
            .selected
            .and_then(|no| visible.iter().position(|p| p.no == no));
        let i = match key {
            "home" => 0,
            "end" => visible.len() - 1,
            "down" => at.map(|a| (a + 1).min(visible.len() - 1)).unwrap_or(0),
            _ => at.map(|a| a.saturating_sub(1)).unwrap_or(0),
        };
        let p = visible[i].clone();
        self.select(&p, cx);
        self.scroll.scroll_to_item(i, ScrollStrategy::Center);
        cx.stop_propagation();
    }

    fn use_keys(&mut self, cx: &mut Context<Self>) {
        let keys = parse_key_lines(&self.keys.read(cx).value());
        capture::set_session_keys(keys, cx);
        cx.notify();
    }
}

fn dirs_home() -> std::path::PathBuf {
    std::env::var_os("USERPROFILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_default()
}

/// "Name: hex" or just the hex, one per line.
fn parse_key_lines(text: &str) -> Vec<SessionKey> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|line| match line.find([':', '=']) {
            Some(at) => SessionKey {
                name: line[..at].trim().to_owned(),
                hex: line[at + 1..].trim().to_owned(),
            },
            None => SessionKey {
                name: String::new(),
                hex: line.to_owned(),
            },
        })
        .collect()
}

impl Focusable for PacketViewer {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn button(
    id: &'static str,
    glyph: Glyph,
    label: &'static str,
    enabled: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(4.))
        .py(px(3.))
        .px(px(10.))
        .rounded(px(2.))
        .bg(theme::button_bg())
        .text_color(theme::button_fg())
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::button_hover()))
        })
        .when(!enabled, |d| d.opacity(0.5))
        .child(icon(glyph, px(14.)).text_color(theme::button_fg()))
        .child(label)
}

fn action(
    id: impl Into<SharedString>,
    glyph: Glyph,
    tip: impl Into<SharedString>,
    checked: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let tip: SharedString = tip.into();
    parts::action_button(id, glyph)
        .cursor_pointer()
        .when(checked, |d| {
            d.bg(rgba(0xffffff1f))
                .border_1()
                .border_color(theme::focus_border())
        })
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
}

fn separator() -> AnyElement {
    div()
        .w(px(1.))
        .h(px(18.))
        .mx(px(2.))
        .bg(border())
        .into_any_element()
}

/// A segmented control's button (`.pv-seg button`).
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

fn check(id: &'static str, label: &'static str, on: bool) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(4.))
        .cursor_pointer()
        .whitespace_nowrap()
        .child(
            div()
                .size(px(14.))
                .rounded(px(3.))
                .border_1()
                .border_color(theme::input_border())
                .bg(theme::input_bg())
                .flex()
                .items_center()
                .justify_center()
                .when(on, |d| d.child(icon(icons::CHECK, px(12.)))),
        )
        .child(label)
}

/// The table's columns: width (None: the rest), right-aligned.
const COLUMNS: [(&str, Option<f32>, bool); 9] = [
    ("No.", Some(56.), true),
    ("Time", Some(76.), true),
    ("Dir", Some(34.), false),
    ("Server", Some(50.), false),
    ("Source", Some(150.), false),
    ("Destination", Some(150.), false),
    ("Protocol", Some(64.), false),
    ("Len", Some(46.), true),
    ("Info", None, false),
];

fn cell(i: usize, text: impl Into<SharedString>) -> gpui_kit::Div {
    let (_, width, right) = COLUMNS[i];
    let d = div()
        .px(px(6.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis();
    let d = match width {
        Some(w) => d.w(px(w)).flex_none(),
        None => d.flex_1().min_w_0(),
    };
    d.when(right, |d| d.flex().justify_end()).child(text.into())
}

/// The bytes as a hex dump: the selected layer highlighted, the rest coloured by the innermost layer covering them.
fn hex_dump(
    data: &[u8],
    layers: &[Layer],
    selected: Option<usize>,
    view: gpui_kit::WeakEntity<PacketViewer>,
) -> AnyElement {
    let mut owner = vec![None; data.len()];
    for (i, l) in layers.iter().enumerate() {
        let end = (l.offset + l.length).min(data.len());
        for o in owner.iter_mut().take(end).skip(l.offset) {
            *o = Some(i);
        }
    }
    let sel = selected.and_then(|s| layers.get(s));
    let in_sel = |k: usize| sel.is_some_and(|l| k >= l.offset && k < l.offset + l.length);
    let rows = (0..data.len()).step_by(16).map(|i| {
        let mut bytes = div().flex();
        let mut chars = div().flex();
        for j in 0..16 {
            let k = i + j;
            if j == 8 {
                bytes = bytes.child(div().w(px(8.)));
            }
            if k >= data.len() {
                bytes = bytes.child(div().w(px(22.)));
                continue;
            }
            let b = data[k];
            let hl = in_sel(k);
            let colour = (!hl)
                .then(|| owner[k].map(|o| rgb(layers[o].color)))
                .flatten();
            let pick = owner[k];
            let style = |d: gpui_kit::Stateful<gpui_kit::Div>| {
                d.cursor_pointer()
                    .when(hl, |d| d.bg(rgb(0x264f78)).text_color(rgb(0xffffff)))
                    .when_some(colour, |d, c| d.text_color(c))
            };
            let (v1, v2) = (view.clone(), view.clone());
            bytes = bytes.child(
                style(div().id(SharedString::from(format!("pv-b-{k}"))))
                    .w(px(22.))
                    .flex()
                    .justify_center()
                    .child(hx(b as u64, 2))
                    .on_click(move |_, _, cx| {
                        if let Some(o) = pick {
                            let _ = v1.update(cx, |v, cx| {
                                v.layer = Some(o);
                                cx.notify();
                            });
                        }
                    }),
            );
            chars = chars.child(
                style(div().id(SharedString::from(format!("pv-c-{k}"))))
                    .child(if (0x20..0x7f).contains(&b) {
                        (b as char).to_string()
                    } else {
                        ".".into()
                    })
                    .on_click(move |_, _, cx| {
                        if let Some(o) = pick {
                            let _ = v2.update(cx, |v, cx| {
                                v.layer = Some(o);
                                cx.notify();
                            });
                        }
                    }),
            );
        }
        div()
            .flex()
            .gap(px(12.))
            .whitespace_nowrap()
            .child(div().text_color(rgb(0x858585)).child(hx(i as u64, 4)))
            .child(bytes)
            .child(chars)
    });
    div()
        .id("pv-hex")
        .flex_shrink(1.)
        .min_w(px(160.))
        .overflow_scroll()
        .px(px(10.))
        .py(px(6.))
        .font_family(theme::MONO_FONT)
        .text_size(px(11.5))
        .line_height(px(17.))
        .children(rows)
        .into_any_element()
}

impl PacketViewer {
    fn render_detail(&self, p: &Packet, cx: &mut Context<Self>) -> AnyElement {
        let layers = &p.dissection.layers;
        let summary = &p.dissection.summary;
        let k = knowledge::knowledge(cx);
        let phase = k
            .protocols
            .iter()
            .find_map(|pr| pr.phase(&summary.server).cloned());
        let head = summary
            .messages
            .first()
            .cloned()
            .unwrap_or_else(|| summary.protocol.clone());
        let about = div()
            .px(px(12.))
            .py(px(8.))
            .border_b_1()
            .border_color(border())
            .bg(rgb(0x212a33))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(icon(icons::INFO, px(14.)))
                    .child(head)
                    .when_some(phase.clone(), |d, ph| {
                        let tip = ph.about.clone();
                        d.child(
                            div()
                                .id("pv-phase")
                                .px(px(6.))
                                .rounded(px(3.))
                                .bg(rgba(0x4fc1ff26))
                                .text_color(rgb(0x4fc1ff))
                                .text_size(px(11.))
                                .child(ph.name)
                                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                        )
                    })
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::NORMAL)
                            .text_color(theme::description_foreground())
                            .child(if p.frame.direction == Direction::Tx {
                                "sent by the console"
                            } else {
                                "received by the console"
                            }),
                    ),
            )
            .when(!summary.about.is_empty(), |d| {
                d.child(
                    div()
                        .mt(px(4.))
                        .line_height(px(17.))
                        .child(summary.about.clone()),
                )
            })
            .when_some(phase, |d, ph| {
                d.child(
                    div()
                        .mt(px(4.))
                        .text_size(px(11.5))
                        .line_height(px(16.))
                        .text_color(theme::description_foreground())
                        .child(ph.about),
                )
            });
        let tree = layers.iter().enumerate().map(|(i, l)| {
            let open = !self.closed.contains(&i);
            let selected = self.layer == Some(i);
            div()
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(SharedString::from(format!("pv-layer-{i}")))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(8.))
                        .py(px(1.))
                        .border_l_3()
                        .border_color(rgb(l.color))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(rgb(0x37373d)))
                        .when(!selected, |d| d.hover(|s| s.bg(theme::list_hover())))
                        .child(icon(
                            if open {
                                icons::CHEVRON_DOWN
                            } else {
                                icons::CHEVRON_RIGHT
                            },
                            px(14.),
                        ))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(l.label.clone()),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.layer = Some(i);
                            if !this.closed.remove(&i) {
                                this.closed.insert(i);
                            }
                            cx.notify();
                        })),
                )
                .when(open, |d| {
                    d.child(
                        div()
                            .pl(px(30.))
                            .pt(px(1.))
                            .pb(px(4.))
                            .when_some(l.about.clone(), |d, a| {
                                d.child(
                                    div()
                                        .mr(px(12.))
                                        .mt(px(2.))
                                        .mb(px(3.))
                                        .font_family(theme::UI_FONT)
                                        .line_height(px(16.))
                                        .text_color(theme::description_foreground())
                                        .child(a),
                                )
                            })
                            .children(l.fields.iter().map(|f| {
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .child(
                                        div()
                                            .text_color(rgb(0x75beff))
                                            .child(format!("{}:", f.name)),
                                    )
                                    .child(f.value.clone())
                            })),
                    )
                })
        });
        div()
            .id("pv-detail")
            .flex_1()
            .min_w(px(260.))
            .overflow_y_scroll()
            .border_r_1()
            .border_color(border())
            .child(about)
            .child(
                div()
                    .py(px(4.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.5))
                    .children(tree),
            )
            .into_any_element()
    }

    fn render_keys(&self, cx: &mut Context<Self>) -> AnyElement {
        let parsed = parse_key_lines(&self.keys.read(cx).value());
        let bad = parsed
            .iter()
            .filter(|k| capture::parse_key(&k.hex).is_none())
            .count();
        let decrypted = capture::state(cx)
            .map(|s| {
                s.packets
                    .iter()
                    .filter(|p| {
                        p.dissection.layers.iter().any(|l| {
                            l.fields
                                .iter()
                                .any(|f| f.name == "Encrypted" && f.value.contains("decrypted"))
                        })
                    })
                    .count()
            })
            .unwrap_or(0);
        let n = parsed.len();
        div()
            .w(px(380.))
            .flex_none()
            .flex()
            .flex_col()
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
                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).text_size(px(11.)).child("SESSION KEYS"))
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child(if decrypted > 0 { format!("{decrypted} packet{} decrypted", if decrypted == 1 { "" } else { "s" }) } else { String::new() }),
                    )
                    .child(div().flex_1())
                    .child(action("pv-keys-close", icons::CLOSE, "Close", false).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.side = Side::None;
                        this.save(cx);
                        cx.notify();
                    }))),
            )
            .child(
                div()
                    .px(px(8.))
                    .py(px(6.))
                    .text_size(px(11.5))
                    .line_height(px(16.))
                    .text_color(theme::description_foreground())
                    .child("Medius encrypts SCERT records with a 64-byte RC4 key per connection, sent RSA-encrypted in SERVER_CRYPTKEY_PEER. Paste keys here (from your server's log or the game's memory), one per line, optionally named first (\"MLS: 01 02 …\"). Each encrypted record is tried with every key; the record's hash confirms the right one."),
            )
            .child(
                div()
                    .mx(px(8.))
                    .rounded(px(2.))
                    .border_1()
                    .border_color(theme::input_border())
                    .bg(theme::input_bg())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.5))
                    .child(Textarea::new(&self.keys).appearance(false)),
            )
            .when(bad > 0, |d| {
                d.child(
                    div()
                        .px(px(8.))
                        .py(px(6.))
                        .text_color(rgb(0xf48771))
                        .child(format!("{bad} line{} not 64 bytes of hex.", if bad == 1 { " is" } else { "s are" })),
                )
            })
            .child(
                div().px(px(8.)).py(px(6.)).child(
                    button("pv-use-keys", icons::KEY, if n == 1 { "Use 1 key" } else { "Use the keys" }, bad == 0)
                        .when(bad == 0, |d| d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.use_keys(cx)))),
                ),
            )
            .into_any_element()
    }
}

impl Render for PacketViewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let services = service::services(cx);
        // A source that is gone (its pack turned off) falls back to the emulator.
        if self
            .source
            .as_ref()
            .is_some_and(|k| !services.iter().any(|s| &s.key == k))
        {
            self.source = None;
        }
        let state = capture::state(cx);
        let all: Vec<Packet> = state.map(|s| s.packets.clone()).unwrap_or_default();
        let live = state.and_then(|s| s.capturing.clone());
        let problem = state.map(|s| s.problem.clone()).unwrap_or_default();
        let status: Option<ps2pb::NetworkStatus> = state.and_then(|s| s.status.clone());
        let source_file = state.and_then(|s| s.source_file.clone());
        let keys_count = state.map(|s| s.keys.len()).unwrap_or(0);
        let visible = self.visible(cx);
        let first = all.first().map(|p| p.frame.timestamp_us).unwrap_or(0);
        let protocols: BTreeSet<String> = all
            .iter()
            .map(|p| p.dissection.summary.protocol.clone())
            .collect();
        let mut counts: HashMap<String, usize> = HashMap::new();
        for p in &all {
            if !p.dissection.summary.server.is_empty() {
                *counts
                    .entry(p.dissection.summary.server.clone())
                    .or_default() += 1;
            }
        }
        // Follow the newest packet while capturing, unless one is picked.
        if self.follow
            && live.is_some()
            && self.selected.is_none()
            && visible.len() != self.seen
            && !visible.is_empty()
        {
            self.scroll
                .scroll_to_item(visible.len() - 1, ScrollStrategy::Bottom);
        }
        self.seen = visible.len();
        let can_capture = match self.source() {
            Source::Emulator => {
                crate::contrib::console::target::is_connected(cx)
                    && status.as_ref().is_none_or(|s| s.attached)
            }
            Source::Server(key) => service::control(cx, &key).is_some(),
        };

        // ── Toolbar ──
        let mut toolbar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(4.))
            .bg(rgb(0x3a3a3a))
            .border_b_1()
            .border_color(border());
        toolbar = toolbar.child(if live.is_some() {
            button("pv-stop", icons::DEBUG_STOP, "Stop", true)
                .on_click(cx.listener(|_, _: &ClickEvent, _, cx| capture::stop(cx)))
                .into_any_element()
        } else {
            let tip = if problem.is_empty() {
                "Capture the frames".to_owned()
            } else {
                problem.clone()
            };
            button("pv-capture", icons::RECORD, "Capture", can_capture)
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .when(can_capture, |d| {
                    d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        capture::start(this.source(), this.direction, cx);
                        this.selected = None;
                    }))
                })
                .into_any_element()
        });
        // Where to capture: the emulator's adapter, or each online server Studio runs.
        let mut sources = div()
            .flex()
            .rounded(px(3.))
            .border_1()
            .border_color(border())
            .overflow_hidden();
        sources = sources.child(
            seg("pv-src-emu", "Emulator", self.source.is_none(), true)
                .tooltip(|w, cx| Tooltip::new("The console's network adapter in the emulator: everything it sends and receives").build(w, cx))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if capture::state(cx).is_some_and(|s| s.capturing.is_some()) {
                        return;
                    }
                    this.source = None;
                    this.save(cx);
                    capture::refresh_status(Source::Emulator, cx);
                    cx.notify();
                })),
        );
        for s in &services {
            let key = s.key.clone();
            let on = self.source.as_deref() == Some(s.key.as_str());
            let tip = format!(
                "{}'s own traffic with every console (start it in Online Servers)",
                s.name
            );
            sources = sources.child(
                seg(
                    SharedString::from(format!("pv-src-{}", s.key)),
                    s.name.clone(),
                    on,
                    false,
                )
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if capture::state(cx).is_some_and(|s| s.capturing.is_some()) {
                        return;
                    }
                    this.source = Some(key.clone());
                    this.save(cx);
                    capture::refresh_status(Source::Server(key.clone()), cx);
                    cx.notify();
                })),
            );
        }
        toolbar = toolbar.child(sources);
        let mut directions = div()
            .flex()
            .rounded(px(3.))
            .border_1()
            .border_color(border())
            .overflow_hidden();
        for (i, (label, tip)) in [
            ("Both", "Frames the console sends and receives"),
            ("TX", "Frames the console sends"),
            ("RX", "Frames the console receives"),
        ]
        .into_iter()
        .enumerate()
        {
            directions = directions.child(
                seg(
                    SharedString::from(format!("pv-dir-{i}")),
                    label,
                    self.direction == i as i32,
                    i == 0,
                )
                .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if capture::state(cx).is_some_and(|s| s.capturing.is_some()) {
                        return;
                    }
                    this.direction = i as i32;
                    this.save(cx);
                    cx.notify();
                })),
            );
        }
        toolbar = toolbar
            .child(directions)
            .child(separator())
            .child(
                action(
                    "pv-open",
                    icons::FOLDER_OPENED,
                    "Open a capture file (.pcapng, .pcap)",
                    false,
                )
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.open_file(window, cx)),
                ),
            )
            .child(
                action(
                    "pv-save",
                    icons::SAVE,
                    "Save the packets shown (.pcapng, .pcap)",
                    false,
                )
                .when(!visible.is_empty(), |d| {
                    d.on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.save_file(window, cx)),
                    )
                }),
            )
            .child(
                action("pv-clear", icons::CLEAR_ALL, "Clear", false).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        capture::clear(cx);
                        this.selected = None;
                        cx.notify();
                    },
                )),
            )
            .when_some(source_file, |d, f| {
                let name = std::path::Path::new(&f)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or(f.clone());
                d.child(
                    div()
                        .id("pv-file")
                        .px(px(6.))
                        .rounded(px(3.))
                        .bg(rgba(0x4fc1ff26))
                        .text_color(rgb(0x4fc1ff))
                        .child(name)
                        .tooltip(move |w, cx| Tooltip::new(f.clone()).build(w, cx)),
                )
            })
            .child(separator())
            .child(self.render_filter(can_capture, cx))
            .child(div().flex_1())
            .child(
                action(
                    "pv-composer",
                    icons::EDIT,
                    "Composer: build, edit and inject packets",
                    self.side == Side::Composer,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.side = if this.side == Side::Composer {
                        Side::None
                    } else {
                        Side::Composer
                    };
                    this.save(cx);
                    cx.notify();
                })),
            )
            .child(
                action(
                    "pv-keys",
                    icons::KEY,
                    format!("Session keys for encrypted records ({keys_count})"),
                    self.side == Side::Keys,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.side = if this.side == Side::Keys {
                        Side::None
                    } else {
                        Side::Keys
                    };
                    this.save(cx);
                    cx.notify();
                })),
            )
            .when_some(status.filter(|s| s.attached), |d, a| {
                d.child(
                    div()
                        .text_color(theme::description_foreground())
                        .child(format!(
                            "{} {} · {} sent · {} received{}",
                            if self.source.is_some() {
                                "Server"
                            } else {
                                "Console"
                            },
                            if a.ip.is_empty() {
                                "(no address yet)".to_owned()
                            } else {
                                a.ip.clone()
                            },
                            a.tx_packets,
                            a.rx_packets,
                            if a.dropped > 0 {
                                format!(" · {} dropped", a.dropped)
                            } else {
                                String::new()
                            }
                        )),
                )
            });

        // ── The online flow ──
        let k = knowledge::knowledge(cx);
        let phases: Vec<_> = k.protocols.iter().flat_map(|p| p.phases.clone()).collect();
        let protocol_names: Vec<String> = k
            .protocols
            .iter()
            .map(|p| p.name.clone())
            .filter(|n| !n.is_empty())
            .collect();
        let flow = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .px(px(8.))
            .py(px(4.))
            .border_b_1()
            .border_color(border())
            .when(!protocol_names.is_empty(), |d| {
                d.child(
                    div()
                        .mr(px(6.))
                        .text_color(theme::description_foreground())
                        .child(format!("{}:", protocol_names.join(", "))),
                )
            })
            .children(phases.into_iter().enumerate().map(|(i, ph)| {
                let n = counts.get(&ph.id).copied().unwrap_or(0);
                let on = self.server == ph.id;
                let id = ph.id.clone();
                let tip = ph.about.clone();
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .text_color(theme::description_foreground())
                    .when(i > 0, |d| {
                        d.child(
                            icon(icons::CHEVRON_RIGHT, px(12.))
                                .text_color(theme::description_foreground()),
                        )
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("pv-flow-{}", ph.id)))
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .px(px(8.))
                            .py(px(1.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(if on { rgba(0x00000000) } else { border() })
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .text_color(if on {
                                theme::button_fg()
                            } else {
                                theme::foreground()
                            })
                            .when(on, |d| d.bg(theme::button_bg()))
                            .when(!on, |d| d.hover(|s| s.bg(theme::toolbar_hover())))
                            .when(n == 0 && !on, |d| d.opacity(0.5))
                            .child(ph.id.clone())
                            .child(
                                div()
                                    .font_weight(gpui_kit::FontWeight::NORMAL)
                                    .opacity(0.8)
                                    .child(n.to_string()),
                            )
                            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.server = if this.server == id {
                                    String::new()
                                } else {
                                    id.clone()
                                };
                                cx.notify();
                            })),
                    )
            }));

        // ── Filters ──
        let mut protocol_seg = div()
            .flex()
            .flex_wrap()
            .rounded(px(3.))
            .border_1()
            .border_color(border())
            .overflow_hidden();
        protocol_seg = protocol_seg.child(
            seg("pv-proto-all", "All", self.protocol.is_empty(), true).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.protocol.clear();
                    this.save(cx);
                    cx.notify();
                },
            )),
        );
        for p in &protocols {
            let name = p.clone();
            protocol_seg = protocol_seg.child(
                seg(
                    SharedString::from(format!("pv-proto-{p}")),
                    p.clone(),
                    self.protocol == *p,
                    false,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.protocol = name.clone();
                    this.save(cx);
                    cx.notify();
                })),
            );
        }
        let count_text = if visible.len() == all.len() {
            format!("{} packets", all.len())
        } else {
            format!("{} of {} packets", visible.len(), all.len())
        };
        let filters = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(4.))
            .bg(rgb(0x3a3a3a))
            .border_b_1()
            .border_color(border())
            .child(protocol_seg)
            .child(
                div()
                    .flex_1()
                    .min_w(px(200.))
                    .max_w(px(520.))
                    .child(Input::new(&self.search).small().cleanable(true)),
            )
            .child(
                check("pv-noise", "Hide noise", self.hide_noise)
                    .tooltip(|w, cx| {
                        Tooltip::new("Hide bare TCP ACKs, echoes and DME pings").build(w, cx)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.hide_noise = !this.hide_noise;
                        this.save(cx);
                        cx.notify();
                    })),
            )
            .child(
                check("pv-follow", "Follow", self.follow)
                    .tooltip(|w, cx| {
                        Tooltip::new("Keep the newest packet in view while capturing").build(w, cx)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.follow = !this.follow;
                        this.save(cx);
                        cx.notify();
                    })),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_color(theme::description_foreground())
                    .child(count_text),
            );

        // ── Table ──
        let head = div()
            .flex()
            .flex_none()
            .h(px(ROW))
            .items_center()
            .font_family(theme::UI_FONT)
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .text_size(px(11.))
            .bg(theme::editor_widget_bg())
            .border_b_1()
            .border_color(border())
            .children(
                COLUMNS
                    .iter()
                    .enumerate()
                    .map(|(i, (title, ..))| cell(i, *title)),
            );
        let table: AnyElement = if all.is_empty() {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .font_family(theme::UI_FONT)
                .child(icon(icons::RADIO_TOWER, px(32.)).opacity(0.5))
                .child("No packets yet")
                .child(
                    div()
                        .text_color(theme::description_foreground())
                        .child("Capture while the game is online, or open a capture file."),
                )
                .into_any_element()
        } else {
            let rows = visible.clone();
            let selected = self.selected;
            let view = cx.entity().downgrade();
            uniform_list("pv-rows", rows.len(), move |range, _, _| {
                range
                    .map(|i| {
                        let p = &rows[i];
                        let s = &p.dissection.summary;
                        let is_sel = selected == Some(p.no);
                        let tx = p.frame.direction == Direction::Tx;
                        let picked = p.clone();
                        let view = view.clone();
                        let tip = s.about.clone();
                        div()
                            .id(("pv-row", i))
                            .flex()
                            .h(px(ROW))
                            .items_center()
                            .when(is_sel, |d| d.bg(rgb(0x04395e)).text_color(rgb(0xffffff)))
                            .when(!is_sel, |d| d.hover(|s| s.bg(theme::list_hover())))
                            .when(!tip.is_empty(), |d| {
                                d.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                            })
                            .child(cell(0, p.no.to_string()))
                            .child(cell(
                                1,
                                format!(
                                    "{:.3}",
                                    (p.frame.timestamp_us.saturating_sub(first)) as f64
                                        / 1_000_000.
                                ),
                            ))
                            .child(cell(2, if tx { "TX" } else { "RX" }).when(!is_sel, |d| {
                                d.text_color(if tx { rgb(0x4fc1ff) } else { rgb(0x89d185) })
                            }))
                            .child(cell(3, s.server.clone()))
                            .child(cell(4, s.source.clone()))
                            .child(cell(5, s.destination.clone()))
                            .child(cell(6, s.protocol.clone()).when_some(
                                protocol_colour(&s.protocol).filter(|_| !is_sel),
                                |d, c| d.text_color(c),
                            ))
                            .child(cell(7, p.frame.data.len().to_string()))
                            .child(cell(8, s.info.clone()))
                            .on_click(move |_, _, cx| {
                                let _ = view.update(cx, |v, cx| v.select(&picked, cx));
                            })
                    })
                    .collect()
            })
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        let selected_packet = self
            .selected
            .and_then(|no| visible.iter().find(|p| p.no == no).cloned());
        let bottom: AnyElement = match &selected_packet {
            Some(p) => div()
                .flex()
                .flex_1()
                .min_h_0()
                .child(self.render_detail(p, cx))
                .child(hex_dump(
                    &p.frame.data,
                    &p.dissection.layers,
                    self.layer,
                    cx.entity().downgrade(),
                ))
                .into_any_element(),
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::description_foreground())
                .child("Select a packet to see its layers, what it is for, and its bytes.")
                .into_any_element(),
        };
        let composer = if self.side == Side::Composer {
            let c = self
                .composer
                .get_or_insert_with(|| super::composer::create(window, cx))
                .clone();
            let (picked, source) = (selected_packet.clone(), self.source());
            c.update(cx, |c, _| {
                c.selected = picked;
                c.source = source;
            });
            Some(c)
        } else {
            None
        };
        let main = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .min_h_0()
            .child(
                div()
                    .id("pv-table")
                    .h(gpui_kit::relative(0.45))
                    .min_h(px(120.))
                    .flex()
                    .flex_col()
                    .border_b_1()
                    .border_color(border())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.5))
                    .child(head)
                    .child(table),
            )
            .child(bottom);

        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(12.))
            .bg(theme::editor_bg())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| this.on_key(e, cx)))
            .child(toolbar)
            .when(!problem.is_empty() && all.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(12.))
                        .py(px(6.))
                        .text_color(theme::description_foreground())
                        .border_b_1()
                        .border_color(border())
                        .child(icon(icons::INFO, px(14.)))
                        .child(problem.clone()),
                )
            })
            .child(flow)
            .child(filters)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(main)
                    .when(self.side == Side::Keys, |d| d.child(self.render_keys(cx)))
                    .when_some(composer, |d, c| d.child(c)),
            )
    }
}

impl PacketViewer {
    /// The capture filter controls (`Capture filter` in the web build): which frames the source queues.
    fn render_filter(&self, can_filter: bool, cx: &mut Context<Self>) -> AnyElement {
        let mut kinds = div()
            .flex()
            .rounded(px(3.))
            .border_1()
            .border_color(border())
            .overflow_hidden();
        for (i, (kind, label)) in [
            (FilterKind::None, "None"),
            (FilterKind::Protocol, "Protocol"),
            (FilterKind::Port, "Port"),
            (FilterKind::Ip, "Address"),
        ]
        .into_iter()
        .enumerate()
        {
            kinds = kinds.child(
                seg(
                    SharedString::from(format!("pv-filter-{i}")),
                    label,
                    self.filter_kind == kind,
                    i == 0,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.filter_kind = kind;
                    cx.notify();
                })),
            );
        }
        let value: AnyElement = match self.filter_kind {
            FilterKind::Protocol => {
                let mut protocols = div()
                    .flex()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(border())
                    .overflow_hidden();
                for (i, (p, label)) in FILTER_PROTOCOLS.into_iter().enumerate() {
                    protocols = protocols.child(
                        seg(
                            SharedString::from(format!("pv-filter-p-{i}")),
                            label,
                            self.filter_protocol == p,
                            i == 0,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.filter_protocol = p;
                                cx.notify();
                            },
                        )),
                    );
                }
                protocols.into_any_element()
            }
            FilterKind::Port | FilterKind::Ip => div()
                .w(px(130.))
                .child(Input::new(&self.filter_value).small())
                .into_any_element(),
            FilterKind::None => div().into_any_element(),
        };
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .id("pv-filter-label")
                    .text_color(theme::description_foreground())
                    .child("Capture filter")
                    .tooltip(|w, cx| {
                        Tooltip::new("Which frames the source queues for the capture").build(w, cx)
                    }),
            )
            .child(kinds)
            .child(value)
            .child(
                div()
                    .id("pv-filter-apply")
                    .px(px(10.))
                    .py(px(3.))
                    .rounded(px(2.))
                    .bg(rgb(0x3a3d41))
                    .when(!can_filter, |d| d.opacity(0.5))
                    .when(can_filter, |d| {
                        d.cursor_pointer().hover(|s| s.bg(rgb(0x45494e))).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.apply_filter(cx)),
                        )
                    })
                    .child("Apply"),
            )
            .into_any_element()
    }

    fn apply_filter(&mut self, cx: &mut Context<Self>) {
        let value = self.filter_value.read(cx).value().trim().to_owned();
        let filter = match self.filter_kind {
            FilterKind::None => capture::Filter::None,
            FilterKind::Protocol => capture::Filter::Protocol(self.filter_protocol),
            FilterKind::Port => match value.parse::<u16>() {
                Ok(p) => capture::Filter::Port(p),
                Err(_) => {
                    output::log(cx, "[warning] A port is 0 to 65535.");
                    return;
                }
            },
            FilterKind::Ip => {
                let quad = value.split('.').count() == 4
                    && value.split('.').all(|p| p.parse::<u8>().is_ok());
                if !quad {
                    output::log(
                        cx,
                        "[warning] An address is a dotted quad, like 192.168.1.10.",
                    );
                    return;
                }
                capture::Filter::Ip(value)
            }
        };
        let none = filter == capture::Filter::None;
        capture::set_filter(self.source(), filter, cx, move |result, cx| {
            output::log(
                cx,
                match result {
                    Ok(()) if none => "The capture keeps every frame.".to_owned(),
                    Ok(()) => "The capture keeps only matching frames.".to_owned(),
                    Err(e) => format!("[error] Could not set the capture filter: {e}"),
                },
            )
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_named_and_bare_key_lines() {
        let keys = parse_key_lines("MLS: 01 02\n\n  0a0b  \nMAS=ff");
        assert_eq!(keys.len(), 3);
        assert_eq!(
            (keys[0].name.as_str(), keys[0].hex.as_str()),
            ("MLS", "01 02")
        );
        assert_eq!((keys[1].name.as_str(), keys[1].hex.as_str()), ("", "0a0b"));
        assert_eq!(keys[2].name, "MAS");
    }
}
