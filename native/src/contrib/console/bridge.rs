//! The Code Designer Bridge (`server/src/console/bridge.ts`), for the emulator Studio is connected to: the
//! JSON-lines TCP protocol Code Designer's PCSX2 bridge served on 127.0.0.1:8765, so the scripts in a Mods folder
//! (bots, ESP, CDS installers) run unchanged against this emulator. Each line is a request object, each reply one
//! line back; a connection may carry several, answered in order.
//!
//!   READMEM     {Address, Length, Region: "ee"}    → {Success, Data: base64}
//!   WRITEMEM    {Address, Data: hex, Region: "ee"} → {Success, Message}
//!   SCANPATTERN {SearchPattern: [bytes], Region}   → {Success, MatchAddresses: [EE RAM offsets]}
//!   PAUSE / RESUME                                 → {Success}
//!   COMPILECDS  {Data: source}                     → {Success, Results: [{Success, Hex, Line}], Diagnostics}
//!
//! Addresses are the EE's (as the game sees them); a scan covers EE RAM and reports offsets in it, as Code
//! Designer's.

use std::{
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
};

use futures::{
    StreamExt,
    channel::{mpsc, oneshot},
};
use gpui_kit::{App, AsyncApp};
use serde_json::{Value, json};

use super::{
    cdp::{self, Cdp, pb},
    cheats, target,
};
use crate::base::base64;

pub const PORT: u16 = 8765;
const EE_RAM: u64 = 32 << 20;
/// Bytes a single read asks the emulator for.
const CHUNK: u64 = 4 << 20;
/// Matches reported at most.
const MAX_MATCHES: usize = 100_000;

/// What a request needs from the app: the connected emulator and its CDS compiler.
struct Target {
    cdp: Option<Cdp>,
    compiler: Option<String>,
}

/// Starts the bridge; a port already taken (Code Designer's own bridge running) leaves it off, said in Output.
pub fn start(cx: &mut App) {
    let listener = match TcpListener::bind(("127.0.0.1", PORT)) {
        Ok(l) => l,
        Err(e) => {
            target::log(
                cx,
                format!("Code Designer Bridge not started on 127.0.0.1:{PORT}: {e}"),
            );
            return;
        }
    };
    let (tx, mut rx) = mpsc::unbounded::<oneshot::Sender<Target>>();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || serve(stream, tx));
        }
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(reply) = rx.next().await {
            let snapshot = cx.update(|cx| Target {
                cdp: target::connection(cx),
                compiler: cheats::compiler_program(cx, "ps2"),
            });
            let _ = reply.send(snapshot);
        }
    })
    .detach();
}

fn serve(stream: TcpStream, tx: mpsc::UnboundedSender<oneshot::Sender<Target>>) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { return };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (command, result) = match serde_json::from_str::<Value>(line) {
            Ok(request) => {
                let command = text(&request, "Command").to_uppercase();
                (command, answer(&request, &tx))
            }
            Err(e) => (String::new(), Err(format!("Not a JSON request: {e}"))),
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
        if writeln!(writer, "{reply}").is_err() {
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
    if !region.is_empty() && region != "ee" {
        return Err(format!(
            "Only the EE's memory is served (Region \"ee\"), not \"{region}\"."
        ));
    }
    match command.as_str() {
        "READMEM" => {
            let (Some(address), Some(length)) =
                (number(request, "Address"), number(request, "Length"))
            else {
                return Err("READMEM needs Address and a Length of 1 to 32 MiB.".into());
            };
            if length == 0 || length > EE_RAM {
                return Err("READMEM needs Address and a Length of 1 to 32 MiB.".into());
            }
            let cdp = connected(&snapshot(tx)?)?;
            let data = read(&cdp, "ee", address & 0xffff_ffff, length)?;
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
            let cdp = connected(&snapshot(tx)?)?;
            let len = data.len();
            let request = pb::WriteMemoryRequest {
                address: Some(pb::Address {
                    space: "ee".into(),
                    address,
                }),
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
            let cdp = connected(&snapshot(tx)?)?;
            let overlap = pattern.len() as u64 - 1;
            let mut matches = Vec::new();
            let mut at = 0;
            while at < EE_RAM && matches.len() < MAX_MATCHES {
                let length = (CHUNK + overlap).min(EE_RAM - at);
                let chunk = read(&cdp, "ee-ram", at, length)?;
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
                return Err("COMPILECDS uses the emulator's CDS compiler: set Ps2Emulator: Path in Settings first.".into());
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
    fn a_region_other_than_the_ee_is_refused() {
        let (tx, _rx) = mpsc::unbounded();
        let err = answer(&json!({"Command": "READMEM", "Region": "iop"}), &tx).unwrap_err();
        assert!(err.contains("Only the EE"));
    }
}
