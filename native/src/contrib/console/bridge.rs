//! The Code Designer Bridge (`server/src/console/bridge.ts`), for the emulator Studio is connected to: the
//! JSON-lines TCP protocol Code Designer's PCSX2 bridge served on 127.0.0.1:8765, so the scripts in a Mods folder
//! (bots, ESP, CDS installers) run unchanged against this emulator. Each line is a request object, each reply one
//! line back; a connection may carry several, answered in order.
//!
//!   READMEM     {Address, Length, Region}          → {Success, Data: base64}
//!   WRITEMEM    {Address, Data: hex, Region}       → {Success, Message}
//!   SCANPATTERN {SearchPattern: [bytes], Region}   → {Success, MatchAddresses: [main memory offsets]}
//!   PAUSE / RESUME                                 → {Success}
//!   COMPILECDS  {Data: source}                     → {Success, Results: [{Success, Hex, Line}], Diagnostics}
//!
//! Addresses are the main CPU's (as the game sees them; the PS2's EE); a scan covers main memory and reports offsets
//! in it, as Code Designer's. Region names another of the console's memory spaces, as Describe names them; a scan of
//! the main CPU's space is one of main memory.

use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};

use futures::{
    StreamExt,
    channel::{mpsc, oneshot},
};
use gpui_kit::{App, AsyncApp, Global};
use serde_json::{Value, json};

use super::{
    cdp::{self, Cdp, pb},
    cheats, target,
};
use crate::{base::base64, platform::configuration};

pub const PORT: u16 = 8765;
/// Whether the bridge runs.
pub const SETTING: &str = "console.codeDesignerBridge";
/// The longest request read: all of the PS2's EE RAM as hex, and some.
const LONGEST_LINE: u64 = 72 << 20;
/// The most a script reads at once: the largest console memory.
const MAX_READ: u64 = 128 << 20;
/// Bytes a single read asks the emulator for.
const CHUNK: u64 = 4 << 20;
/// Matches reported at most.
const MAX_MATCHES: usize = 100_000;

/// What a request needs from the app: the connected emulator, what it describes and its CDS compiler.
struct Target {
    cdp: Option<Cdp>,
    compiler: Option<String>,
    description: Option<pb::TargetDescription>,
}

/// The space a request's Region names: the main CPU's without one.
fn region_space(d: &pb::TargetDescription, region: &str) -> Result<String, String> {
    if region.is_empty() {
        return d
            .cpus
            .first()
            .map(|c| c.code_space.clone())
            .ok_or_else(|| "The emulator describes no CPU.".to_owned());
    }
    d.spaces
        .iter()
        .find(|s| s.id == region)
        .map(|s| s.id.clone())
        .ok_or_else(|| {
            let ids: Vec<&str> = d.spaces.iter().map(|s| s.id.as_str()).collect();
            format!(
                "This console has no Region \"{region}\" (it has {}).",
                ids.join(", ")
            )
        })
}

/// The memory a scan covers, and its size: main memory for the main CPU's space.
fn scan_space(d: &pb::TargetDescription, region: &str) -> Result<(String, u64), String> {
    let id = region_space(d, region)?;
    let main = d.cpus.first().is_some_and(|c| c.code_space == id);
    let space = if main {
        target::main_memory(d)
    } else {
        d.spaces.iter().find(|s| s.id == id)
    };
    space
        .filter(|s| s.size > 0 && s.size <= MAX_READ)
        .map(|s| (s.id.clone(), s.size))
        .ok_or_else(|| format!("\"{id}\" is no memory to scan."))
}

fn described(target: &Target) -> Result<&pb::TargetDescription, String> {
    target
        .description
        .as_ref()
        .ok_or_else(|| "The emulator has not described its console yet.".to_owned())
}

/// The bridge while it listens.
struct Bridge {
    address: SocketAddr,
    running: Arc<AtomicBool>,
    accepting: JoinHandle<()>,
}

#[derive(Default)]
struct Current(Option<Bridge>);
impl Global for Current {}

/// Starts the bridge, and stops and starts it as its setting changes.
pub fn register(cx: &mut App) {
    configuration::on_change(cx, |key, cx| {
        if key == SETTING {
            apply(cx);
        }
    });
    apply(cx);
}

fn apply(cx: &mut App) {
    let wanted = configuration::get_bool(cx, SETTING);
    let current = &mut cx.default_global::<Current>().0;
    if wanted == current.is_some() {
        return;
    }
    if let Some(bridge) = current.take() {
        bridge.stop();
        target::log(cx, "Code Designer Bridge stopped.");
        return;
    }
    let (tx, mut rx) = mpsc::unbounded::<oneshot::Sender<Target>>();
    // A port already taken (Code Designer's own bridge running) leaves it off.
    let bridge = match Bridge::listen(PORT, tx) {
        Ok(b) => b,
        Err(e) => {
            target::log(
                cx,
                format!("Code Designer Bridge not started on 127.0.0.1:{PORT}: {e}"),
            );
            return;
        }
    };
    cx.default_global::<Current>().0 = Some(bridge);
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(reply) = rx.next().await {
            let snapshot = cx.update(|cx| Target {
                cdp: target::connection(cx),
                compiler: cheats::compiler_program(cx, &cheats::console_id(cx)),
                description: target::description(cx).cloned(),
            });
            let _ = reply.send(snapshot);
        }
    })
    .detach();
}

impl Bridge {
    fn listen(
        port: u16,
        tx: mpsc::UnboundedSender<oneshot::Sender<Target>>,
    ) -> std::io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let address = listener.local_addr()?;
        let running = Arc::new(AtomicBool::new(true));
        let on = running.clone();
        let accepting = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if !on.load(Ordering::SeqCst) {
                    break;
                }
                let (tx, on) = (tx.clone(), on.clone());
                std::thread::spawn(move || serve(stream, tx, &on));
            }
        });
        Ok(Self {
            address,
            running,
            accepting,
        })
    }

    /// Takes no more connections, and answers nothing more on those open.
    fn stop(self) {
        self.running.store(false, Ordering::SeqCst);
        // The listener waits for a connection: this one ends it, and the port is free once its thread is done.
        if TcpStream::connect_timeout(&self.address, Duration::from_secs(1)).is_ok() {
            let _ = self.accepting.join();
        }
    }
}

/// The next line; None at the end, or when it is too long or no text.
fn next_line(reader: &mut impl BufRead) -> Option<String> {
    let mut line = Vec::new();
    let read = reader
        .take(LONGEST_LINE)
        .read_until(b'\n', &mut line)
        .ok()?;
    if read == 0 || (read as u64 == LONGEST_LINE && line.last() != Some(&b'\n')) {
        return None;
    }
    String::from_utf8(line).ok()
}

fn serve(
    stream: TcpStream,
    tx: mpsc::UnboundedSender<oneshot::Sender<Target>>,
    running: &AtomicBool,
) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    while let Some(line) = next_line(&mut reader) {
        if !running.load(Ordering::SeqCst) {
            return;
        }
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut is_request = true;
        let (command, result) = match serde_json::from_str::<Value>(line) {
            Ok(request) => {
                let command = text(&request, "Command").to_uppercase();
                (command, answer(&request, &tx))
            }
            Err(e) => {
                is_request = false;
                (String::new(), Err(format!("Not a JSON request: {e}")))
            }
        };
        let reply = match result {
            Ok(Value::Object(mut fields)) => {
                fields.insert("Command".into(), json!(command));
                Value::Object(fields)
            }
            Ok(other) => other,
            Err(message) => {
                json!({"Success": false, "Command": command, "Error": message, "Message": message})
            }
        };
        // A web page can make the browser send an HTTP request here, with a bridge request as its body: what does not
        // speak the protocol from its first line on is not listened to.
        if writeln!(writer, "{reply}").is_err() || !is_request {
            return;
        }
    }
}

fn text(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    }
}

/// A number given as a number, a decimal string or a 0x hex string.
fn number(v: &Value, key: &str) -> Option<u64> {
    match v.get(key)? {
        Value::Number(n) => n.as_u64().or_else(|| n.as_i64().map(|i| i as u64)),
        Value::String(s) => {
            let s = s.trim();
            match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                Some(hex) => u64::from_str_radix(hex, 16).ok(),
                None => s.parse().ok(),
            }
        }
        _ => None,
    }
}

fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    let clean: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.is_empty() || !clean.len().is_multiple_of(2) {
        return None;
    }
    (0..clean.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&clean[i..i + 2], 16).ok())
        .collect()
}

/// Every offset in `haystack` (which starts at `base`) where `pattern` starts.
fn find_all(haystack: &[u8], pattern: &[u8], base: u64, out: &mut Vec<u64>) {
    if pattern.is_empty() || haystack.len() < pattern.len() {
        return;
    }
    for (i, w) in haystack.windows(pattern.len()).enumerate() {
        if out.len() >= MAX_MATCHES {
            return;
        }
        if w == pattern {
            out.push(base + i as u64);
        }
    }
}

fn snapshot(tx: &mpsc::UnboundedSender<oneshot::Sender<Target>>) -> Result<Target, String> {
    let (reply, wait) = oneshot::channel();
    tx.unbounded_send(reply)
        .map_err(|_| "Code Designer Studio is closing.".to_owned())?;
    futures::executor::block_on(wait).map_err(|_| "Code Designer Studio is closing.".to_owned())
}

fn connected(target: &Target) -> Result<Cdp, String> {
    target.cdp.clone().ok_or_else(|| {
        "No emulator is connected: start one from Code Designer Studio first.".to_owned()
    })
}

fn read(cdp: &Cdp, space: &str, address: u64, length: u64) -> Result<Vec<u8>, String> {
    let mut data = Vec::with_capacity(length as usize);
    let mut at = 0;
    while at < length {
        let n = CHUNK.min(length - at);
        let request = pb::ReadMemoryRequest {
            range: Some(pb::AddressRange {
                space: space.to_owned(),
                address: address + at,
                length: n,
            }),
            peek: true,
        };
        let c = cdp.clone();
        let reply =
            futures::executor::block_on(cdp::run(
                async move { c.memory_client().read(request).await },
            ))?
            .map_err(|s| cdp::describe(&s))?;
        let mut bytes = reply.into_inner().data;
        bytes.resize(n as usize, 0);
        data.extend_from_slice(&bytes);
        at += n;
    }
    Ok(data)
}

fn answer(
    request: &Value,
    tx: &mpsc::UnboundedSender<oneshot::Sender<Target>>,
) -> Result<Value, String> {
    let command = text(request, "Command").to_uppercase();
    let region = text(request, "Region").to_lowercase();
    match command.as_str() {
        "READMEM" => {
            let (Some(address), Some(length)) =
                (number(request, "Address"), number(request, "Length"))
            else {
                return Err("READMEM needs Address and a Length of 1 to 128 MiB.".into());
            };
            if length == 0 || length > MAX_READ {
                return Err("READMEM needs Address and a Length of 1 to 128 MiB.".into());
            }
            let target = snapshot(tx)?;
            let cdp = connected(&target)?;
            let space = region_space(described(&target)?, &region)?;
            let data = read(&cdp, &space, address & 0xffff_ffff, length)?;
            Ok(json!({"Success": true, "Data": base64::encode(&data)}))
        }
        "WRITEMEM" => {
            let (Some(address), Some(data)) = (
                number(request, "Address"),
                hex_bytes(&text(request, "Data")),
            ) else {
                return Err("WRITEMEM needs Address and Data as hex bytes.".into());
            };
            let address = address & 0xffff_ffff;
            let target = snapshot(tx)?;
            let cdp = connected(&target)?;
            let space = region_space(described(&target)?, &region)?;
            let len = data.len();
            let request = pb::WriteMemoryRequest {
                address: Some(pb::Address { space, address }),
                data,
            };
            let reply = futures::executor::block_on(cdp::run(async move {
                cdp.memory_client().write(request).await
            }))?
            .map_err(|s| cdp::describe(&s))?;
            let written = match reply.into_inner().written {
                0 => len as u64,
                n => n,
            };
            Ok(json!({
                "Success": true,
                "Message": format!("wrote {written} byte(s) at 0x{address:08X}"),
            }))
        }
        "SCANPATTERN" => {
            let pattern: Option<Vec<u8>> = request
                .get("SearchPattern")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .map(|b| b.as_u64().filter(|b| *b <= 255).map(|b| b as u8))
                        .collect::<Option<Vec<u8>>>()
                })
                .unwrap_or(None)
                .filter(|p| !p.is_empty());
            let Some(pattern) = pattern else {
                return Err("SCANPATTERN needs SearchPattern as a list of bytes.".into());
            };
            let target = snapshot(tx)?;
            let cdp = connected(&target)?;
            let (space, size) = scan_space(described(&target)?, &region)?;
            let overlap = pattern.len() as u64 - 1;
            let mut matches = Vec::new();
            let mut at = 0;
            while at < size && matches.len() < MAX_MATCHES {
                let length = (CHUNK + overlap).min(size - at);
                let chunk = read(&cdp, &space, at, length)?;
                let mut found = Vec::new();
                find_all(&chunk, &pattern, at, &mut found);
                // A match in the overlap is found again by the next chunk.
                matches.extend(found.into_iter().filter(|m| *m < at + CHUNK));
                at += CHUNK;
            }
            matches.truncate(MAX_MATCHES);
            Ok(json!({"Success": true, "MatchAddresses": matches}))
        }
        "PAUSE" | "RESUME" => {
            let cdp = connected(&snapshot(tx)?)?;
            let pause = command == "PAUSE";
            futures::executor::block_on(cdp::run(async move {
                let mut c = cdp.execution_client();
                if pause {
                    c.pause(pb::PauseRequest {}).await.map(|_| ())
                } else {
                    c.resume(pb::ResumeRequest {}).await.map(|_| ())
                }
            }))?
            .map_err(|s| cdp::describe(&s))?;
            Ok(json!({"Success": true}))
        }
        "COMPILECDS" => {
            let Some(program) = snapshot(tx)?.compiler else {
                return Err("COMPILECDS uses the console's CDS compiler: set the path of an emulator that has one in Settings first.".into());
            };
            let out = cheats::run_cds_json(&program, &text(request, "Data"), None)?;
            Ok(compile_reply(&out))
        }
        _ => Err(format!(
            "Unknown command \"{command}\" (this bridge serves READMEM, WRITEMEM, SCANPATTERN, PAUSE, RESUME and COMPILECDS)."
        )),
    }
}

/// The emulator's `cds compile --json` output as Code Designer's COMPILECDS reply.
fn compile_reply(out: &Value) -> Value {
    let severity = |s: &str| match s {
        "hint" | "info" => 0,
        "warning" => 1,
        _ => 2,
    };
    let results: Vec<Value> = out["codes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            json!({
                "Success": true,
                "Hex": format!("{} {}", c["code"].as_str().unwrap_or(""), c["value"].as_str().unwrap_or("")),
                "Line": c["line"],
            })
        })
        .collect();
    let diagnostics: Vec<Value> = out["diagnostics"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|d| {
            json!({
                "Severity": severity(d["severity"].as_str().unwrap_or("error")),
                "Message": d["message"],
                "Line": d["line"],
                "Column": d["column"],
                "Code": d["code"],
            })
        })
        .collect();
    json!({
        "Success": !out["errors"].as_bool().unwrap_or(false),
        "Results": results,
        "Diagnostics": diagnostics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_match() {
        let mut out = Vec::new();
        find_all(b"abcabcab", b"abc", 0x100, &mut out);
        assert_eq!(out, [0x100, 0x103]);
    }

    #[test]
    fn reads_numbers_and_hex_as_scripts_send_them() {
        let v = json!({"A": 0x20_1000, "B": "0x00201000", "C": "2101248", "D": "x"});
        assert_eq!(number(&v, "A"), Some(0x20_1000));
        assert_eq!(number(&v, "B"), Some(0x20_1000));
        assert_eq!(number(&v, "C"), Some(0x20_1000));
        assert_eq!(number(&v, "D"), None);
        assert_eq!(hex_bytes("0a 0B ff"), Some(vec![0x0a, 0x0b, 0xff]));
        assert_eq!(hex_bytes("abc"), None);
    }

    #[test]
    fn compile_output_becomes_code_designers_reply() {
        let out = json!({
            "codes": [{"code": "20100000", "value": "00000001", "line": 3}],
            "errors": false,
            "diagnostics": [{"severity": "warning", "message": "m", "line": 2, "column": 1, "code": "W1"}],
        });
        let reply = compile_reply(&out);
        assert_eq!(reply["Success"], true);
        assert_eq!(reply["Results"][0]["Hex"], "20100000 00000001");
        assert_eq!(reply["Diagnostics"][0]["Severity"], 1);
    }

    #[test]
    fn regions_are_the_consoles_spaces() {
        let space = |id: &str, kind: pb::SpaceKind, size| pb::MemorySpace {
            id: id.into(),
            kind: kind as i32,
            size,
            writable: true,
            cpus: vec!["gekko".into()],
            ..Default::default()
        };
        let d = pb::TargetDescription {
            cpus: vec![pb::Cpu {
                id: "gekko".into(),
                code_space: "gekko".into(),
                ..Default::default()
            }],
            spaces: vec![
                space("gekko", pb::SpaceKind::CpuBus, 1 << 32),
                space("main-ram", pb::SpaceKind::Memory, 24 << 20),
                space("aram", pb::SpaceKind::Memory, 16 << 20),
            ],
            ..Default::default()
        };
        assert_eq!(region_space(&d, "").unwrap(), "gekko");
        assert_eq!(region_space(&d, "aram").unwrap(), "aram");
        assert!(region_space(&d, "ee").unwrap_err().contains("main-ram"));
        // The CPU's whole bus is no memory to scan: its RAM is.
        let ram = ("main-ram".to_owned(), 24 << 20);
        assert_eq!(scan_space(&d, "").unwrap(), ram);
        assert_eq!(scan_space(&d, "gekko").unwrap(), ram);
        assert_eq!(scan_space(&d, "aram").unwrap().0, "aram");
    }

    /// Sends `text` to a bridge with no emulator; the answers until it closes, or as many as `answers`.
    fn ask(bridge: &Bridge, text: &str, answers: usize) -> Vec<Value> {
        let mut stream = TcpStream::connect(bridge.address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream.write_all(text.as_bytes()).unwrap();
        BufReader::new(stream)
            .lines()
            .map_while(Result::ok)
            .take(answers)
            .map(|l| serde_json::from_str(&l).unwrap())
            .collect()
    }

    #[test]
    fn a_web_pages_request_is_not_carried_out() {
        let (tx, mut rx) = mpsc::unbounded();
        let bridge = Bridge::listen(0, tx).unwrap();
        let answers = ask(
            &bridge,
            "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n{\"Command\":\"PAUSE\"}\n",
            9,
        );
        // Told once that it is no request, then closed; the emulator was never asked for.
        assert!(answers.len() <= 1);
        assert!(rx.try_recv().is_err());
        bridge.stop();
    }

    #[test]
    fn answers_several_requests_and_frees_its_port_when_stopped() {
        let (tx, _rx) = mpsc::unbounded();
        let bridge = Bridge::listen(0, tx.clone()).unwrap();
        let answers = ask(
            &bridge,
            "{\"Command\":\"one\"}\n\n{\"Command\":\"two\"}\n",
            2,
        );
        assert_eq!(answers[0]["Command"], "ONE");
        assert_eq!(answers[1]["Command"], "TWO");
        let port = bridge.address.port();
        bridge.stop();
        Bridge::listen(port, tx).unwrap().stop();
    }

    #[test]
    fn a_line_without_an_end_is_not_read_for_ever() {
        let mut endless = BufReader::new(std::io::repeat(b'x'));
        assert_eq!(next_line(&mut endless), None);
    }
}
