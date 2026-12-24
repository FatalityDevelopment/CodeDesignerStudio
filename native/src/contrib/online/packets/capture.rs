//! The Packet Viewer's packets (`web/src/contrib/network/capture.ts`): a live capture, or a .pcap(ng) file. A live
//! capture comes from the connected emulator's network adapter (`ps2debug.v1.Network`: every frame the console sends
//! and receives), or from a game's online server Studio runs (the same service on its control port: the server's
//! own traffic with every console, real ones included). Kept here rather than in the view, so a capture goes on
//! while its tab is hidden.

use std::{future::Future, sync::Arc, time::Duration};

use gpui_kit::{App, AsyncApp, Global};
use serde_json::{Value, json};

use super::{
    dissect::{self, Dissection},
    knowledge::{self, Knowledge},
    pcap::{CapturedFrame, Direction},
    pcapng,
};
use crate::{
    base::storage,
    contrib::{
        console::{
            cdp::{self, Cdp, ps2pb},
            target,
        },
        online::service,
    },
};

/// Packets kept at most: the oldest go first.
const MAX_PACKETS: usize = 100_000;
const POLL: Duration = Duration::from_millis(250);
const KEYS_STORAGE: &str = "network.sessionKeys";

#[derive(Clone, Debug)]
pub struct Packet {
    /// 1-based, in capture order.
    pub no: u64,
    pub frame: CapturedFrame,
    pub dissection: Dissection,
}

/// Where a live capture reads from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The connected emulator's network adapter.
    Emulator,
    /// A game's online server Studio runs (its service key).
    Server(String),
}

/// A Medius RC4 session key the dissector tries on encrypted SCERT records.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionKey {
    pub name: String,
    pub hex: String,
}

#[derive(Default)]
pub struct Capture {
    pub packets: Vec<Packet>,
    pub capturing: Option<Source>,
    /// The source's adapter or capture state, as it last reported it.
    pub status: Option<ps2pb::NetworkStatus>,
    /// Why there is no capture, or "".
    pub problem: String,
    /// The .pcap or .pcapng file shown, when the packets came from one.
    pub source_file: Option<String>,
    pub keys: Vec<SessionKey>,
    next: u64,
    /// Bumped by every start and stop, so an old poll loop ends.
    generation: u64,
}

impl Global for Capture {}

pub fn state(cx: &App) -> Option<&Capture> {
    cx.try_global::<Capture>()
}

fn capture(cx: &mut App) -> &mut Capture {
    if !cx.has_global::<Capture>() {
        let keys = storage::get(KEYS_STORAGE)
            .and_then(|v| v.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|k| {
                Some(SessionKey {
                    name: k["name"].as_str()?.to_owned(),
                    hex: k["hex"].as_str()?.to_owned(),
                })
            })
            .collect();
        cx.set_global(Capture {
            keys,
            next: 1,
            ..Default::default()
        });
    }
    cx.global_mut::<Capture>()
}

/// A key as typed: 64 bytes of hex (spaces, commas and 0x prefixes allowed), or None.
pub fn parse_key(text: &str) -> Option<Vec<u8>> {
    let clean: String = text
        .to_lowercase()
        .replace("0x", "")
        .chars()
        .filter(|c| !c.is_whitespace() && *c != ',')
        .collect();
    if clean.len() != 128 || !clean.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    (0..64)
        .map(|i| u8::from_str_radix(&clean[i * 2..i * 2 + 2], 16).ok())
        .collect()
}

fn key_bytes(keys: &[SessionKey]) -> Vec<Vec<u8>> {
    keys.iter().filter_map(|k| parse_key(&k.hex)).collect()
}

/// Dissects a frame as the viewer does (the packs' knowledge, the session keys): the composer's preview.
pub fn dissect_frame(frame: &[u8], cx: &App) -> Dissection {
    let k = knowledge::knowledge(cx);
    let keys = state(cx).map(|s| key_bytes(&s.keys)).unwrap_or_default();
    dissect::dissect(
        frame,
        &dissect::Context {
            knowledge: &k,
            keys: &keys,
        },
    )
}

/// Which frames a source keeps for the capture: every frame, a protocol, a port, or an address.
#[derive(Clone, Debug, PartialEq)]
pub enum Filter {
    None,
    Protocol(ps2pb::NetProtocol),
    Port(u16),
    Ip(String),
}

pub fn set_filter(
    source: Source,
    filter: Filter,
    cx: &mut App,
    done: impl FnOnce(Result<(), String>, &mut App) + 'static,
) {
    let c = match channel(&source, cx) {
        Ok(c) => c,
        Err(e) => return done(Err(e), cx),
    };
    let by = match filter {
        Filter::None => None,
        Filter::Protocol(p) => Some(ps2pb::capture_filter::By::Protocol(p as i32)),
        Filter::Port(p) => Some(ps2pb::capture_filter::By::Port(p as u32)),
        Filter::Ip(ip) => Some(ps2pb::capture_filter::By::Ip(ip)),
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let reply = cdp::run(async move {
            c.network_client()
                .set_filter(ps2pb::CaptureFilter { by })
                .await
                .map(|_| ())
                .map_err(|s| explain(&s))
        })
        .await;
        cx.update(|cx| done(reply.and_then(|r| r), cx));
    })
    .detach();
}

/// Puts a frame on the wire: Rx as if the console received it, Tx out from the console.
pub fn inject(
    source: Source,
    frame: Vec<u8>,
    direction: Direction,
    cx: &mut App,
    done: impl FnOnce(Result<bool, String>, &mut App) + 'static,
) {
    let c = match channel(&source, cx) {
        Ok(c) => c,
        Err(e) => return done(Err(e), cx),
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let reply = cdp::run(async move {
            c.network_client()
                .inject(ps2pb::InjectRequest {
                    direction: if direction == Direction::Rx {
                        ps2pb::NetDirection::NetRx as i32
                    } else {
                        ps2pb::NetDirection::NetTx as i32
                    },
                    frame,
                })
                .await
                .map(|r| r.into_inner().accepted)
                .map_err(|s| explain(&s))
        })
        .await;
        cx.update(|cx| done(reply.and_then(|r| r), cx));
    })
    .detach();
}

/// Replaces the session keys, and reads every packet again with them.
pub fn set_session_keys(keys: Vec<SessionKey>, cx: &mut App) {
    let saved: Vec<Value> = keys
        .iter()
        .map(|k| json!({ "name": k.name, "hex": k.hex }))
        .collect();
    storage::set(KEYS_STORAGE, Value::Array(saved));
    capture(cx).keys = keys;
    redissect(cx);
}

fn add(frames: Vec<CapturedFrame>, cx: &mut App) {
    if frames.is_empty() {
        return;
    }
    let k: Arc<Knowledge> = knowledge::knowledge(cx);
    let keys = key_bytes(&capture(cx).keys);
    let dissected = dissect_all(frames, &k, &keys);
    push(dissected, cx);
}

fn dissect_all(
    frames: Vec<CapturedFrame>,
    knowledge: &Knowledge,
    keys: &[Vec<u8>],
) -> Vec<(CapturedFrame, Dissection)> {
    let context = dissect::Context { knowledge, keys };
    frames
        .into_iter()
        .map(|frame| {
            let dissection = dissect::dissect(&frame.data, &context);
            (frame, dissection)
        })
        .collect()
}

fn push(dissected: Vec<(CapturedFrame, Dissection)>, cx: &mut App) {
    let c = capture(cx);
    for (frame, dissection) in dissected {
        c.packets.push(Packet {
            no: c.next,
            frame,
            dissection,
        });
        c.next += 1;
    }
    if c.packets.len() > MAX_PACKETS {
        let extra = c.packets.len() - MAX_PACKETS;
        c.packets.drain(..extra);
    }
    cx.refresh_windows();
}

/// Dissects every packet again (after the packs or session keys changed).
pub fn redissect(cx: &mut App) {
    let k = knowledge::knowledge(cx);
    let c = capture(cx);
    let keys = key_bytes(&c.keys);
    for p in &mut c.packets {
        p.dissection = dissect::dissect(
            &p.frame.data,
            &dissect::Context {
                knowledge: &k,
                keys: &keys,
            },
        );
    }
    cx.refresh_windows();
}

/// The channel a source is read through.
fn channel(source: &Source, cx: &mut App) -> Result<Cdp, String> {
    match source {
        Source::Emulator => target::is_connected(cx)
            .then(|| target::connection(cx))
            .flatten()
            .ok_or_else(|| "Start or attach to Ps2Emulator to capture its network traffic.".into()),
        Source::Server(key) => service::control(cx, key).ok_or_else(|| {
            "Start the online server (Online Servers) to capture its traffic.".into()
        }),
    }
}

fn explain(status: &tonic::Status) -> String {
    if status.code() == tonic::Code::Unimplemented {
        "This program has no network capture (it serves no ps2debug.v1.Network).".into()
    } else {
        cdp::describe(status)
    }
}

/// Asks a source how its capture is.
pub fn refresh_status(source: Source, cx: &mut App) {
    let c = match channel(&source, cx) {
        Ok(c) => c,
        Err(e) => {
            let s = capture(cx);
            s.status = None;
            s.problem = e;
            cx.refresh_windows();
            return;
        }
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let reply = cdp::run(async move {
            c.network_client().status(ps2pb::Empty {}).await.map(|r| r.into_inner()).map_err(|s| explain(&s))
        })
        .await;
        cx.update(|cx| {
            let s = capture(cx);
            match reply {
                Ok(Ok(status)) => {
                    s.problem = if !status.attached && source == Source::Emulator {
                        "The emulator has no network adapter attached: add one in Console Setup (expansion bay), or start Ps2Emulator with --network.".into()
                    } else {
                        String::new()
                    };
                    if s.capturing.is_some() && !status.capturing {
                        s.capturing = None;
                    }
                    s.status = Some(status);
                }
                Ok(Err(e)) | Err(e) => {
                    s.status = None;
                    s.problem = e;
                }
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Starts capturing from `source`, frames going `direction` (NET_BOTH, NET_TX, NET_RX).
pub fn start(source: Source, direction: i32, cx: &mut App) {
    let c = match channel(&source, cx) {
        Ok(c) => c,
        Err(e) => {
            capture(cx).problem = e;
            cx.refresh_windows();
            return;
        }
    };
    let generation = {
        let s = capture(cx);
        s.generation += 1;
        if s.source_file.is_some() {
            s.packets.clear();
            s.source_file = None;
            s.next = 1;
        }
        s.capturing = Some(source.clone());
        s.problem.clear();
        s.generation
    };
    cx.refresh_windows();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let enable = c.clone();
        let started = cdp::run(async move {
            enable
                .network_client()
                .set_capture(ps2pb::SetCaptureRequest {
                    enable: true,
                    direction,
                    max_queue: 10_000,
                })
                .await
                .map(|r| r.into_inner())
                .map_err(|s| explain(&s))
        })
        .await;
        match started {
            Ok(Ok(status)) => cx.update(|cx| capture(cx).status = Some(status)),
            Ok(Err(e)) | Err(e) => {
                cx.update(|cx| {
                    let s = capture(cx);
                    s.capturing = None;
                    s.problem = e;
                    cx.refresh_windows();
                });
                return;
            }
        }
        loop {
            cx.background_executor().timer(POLL).await;
            let live = cx.update(|cx| {
                state(cx).is_some_and(|s| s.generation == generation && s.capturing.is_some())
            });
            if !live {
                return;
            }
            let take = c.clone();
            let reply = cdp::run(async move {
                take.network_client()
                    .take_captured(ps2pb::TakeCapturedRequest { max: 1000 })
                    .await
                    .map(|r| r.into_inner())
                    .map_err(|s| explain(&s))
            })
            .await;
            match reply {
                Ok(Ok(frames)) => cx.update(|cx| {
                    add(
                        frames
                            .frames
                            .into_iter()
                            .map(|f| CapturedFrame {
                                direction: if f.direction == ps2pb::NetDirection::NetRx as i32 {
                                    Direction::Rx
                                } else {
                                    Direction::Tx
                                },
                                timestamp_us: f.timestamp_us,
                                data: f.data,
                            })
                            .collect(),
                        cx,
                    )
                }),
                Ok(Err(e)) | Err(e) => {
                    cx.update(|cx| {
                        let s = capture(cx);
                        s.capturing = None;
                        s.problem = format!("The capture stopped: {e}");
                        cx.refresh_windows();
                    });
                    return;
                }
            }
        }
    })
    .detach();
}

/// Stops the capture: whatever arrived is kept; the source stops queueing.
pub fn stop(cx: &mut App) {
    let source = {
        let s = capture(cx);
        s.generation += 1;
        s.capturing.take()
    };
    cx.refresh_windows();
    let Some(c) = source.and_then(|s| channel(&s, cx).ok()) else {
        return;
    };
    cdp::spawn(async move {
        let _ = c
            .network_client()
            .set_capture(ps2pb::SetCaptureRequest {
                enable: false,
                direction: 0,
                max_queue: 0,
            })
            .await;
    });
}

pub fn clear(cx: &mut App) {
    let s = capture(cx);
    s.packets.clear();
    s.source_file = None;
    s.next = 1;
    cx.refresh_windows();
}

/// Shows a capture file's packets (in place of what is shown); answers how many. The file is read and its packets
/// taken apart away from the UI, as captures may be large.
pub fn open_file(
    path: std::path::PathBuf,
    cx: &mut App,
) -> impl Future<Output = Result<usize, String>> + use<> {
    let k: Arc<Knowledge> = knowledge::knowledge(cx);
    let keys = key_bytes(&capture(cx).keys);
    let ports = k.all_ports();
    let file = path.clone();
    let read = cx.background_executor().spawn(async move {
        let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
        let mut frames = if pcapng::is_pcapng(&bytes) {
            pcapng::read_pcapng(&bytes, &ports)?
        } else {
            super::pcap::read_pcap(&bytes, &ports)?
        };
        // No more than are kept: the newest.
        frames.drain(..frames.len().saturating_sub(MAX_PACKETS));
        Ok::<_, String>(dissect_all(frames, &k, &keys))
    });
    let cx = cx.to_async();
    async move {
        let dissected = read.await?;
        let n = dissected.len();
        cx.update(|cx| {
            if state(cx).is_some_and(|s| s.capturing.is_some()) {
                stop(cx);
            }
            clear(cx);
            push(dissected, cx);
            capture(cx).source_file = Some(path.display().to_string());
            cx.refresh_windows();
        });
        Ok(n)
    }
}

/// Saves these packets: as .pcapng, or as .pcap when the file is named so.
pub fn save_file(path: &std::path::Path, frames: &[CapturedFrame]) -> Result<(), String> {
    let old = path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("pcap"));
    let bytes = if old {
        super::pcap::write_pcap(frames)
    } else {
        pcapng::write_pcapng(frames)
    };
    crate::base::safe_file::write(path, &bytes).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_session_key_as_typed() {
        let hex: String = (0..64).map(|i| format!("{i:02x}")).collect();
        assert_eq!(parse_key(&hex).unwrap()[63], 63);
        let spaced: String = (0..64).map(|i| format!("0x{i:02X}, ")).collect();
        assert_eq!(parse_key(&spaced), parse_key(&hex));
        assert_eq!(parse_key("12 34"), None);
    }
}
