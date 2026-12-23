//! What Claude's writes to the game's memory changed: the bytes just before and just after, for the chat's patch card,
//! and putting them back. Studio's own `memory_patch` tells both in its answer; an emulator's `write_memory` is
//! read around. Code is told apart from data so the card can show instructions.

use gpui_kit::{App, AsyncApp};
use serde_json::{Value, json};

use super::{
    ai_code::{around, listing, spawn_tool},
    ai_labels::code_space,
    cdp::{self, pb},
    memory_dump,
    memory_edits::Source,
    target,
};
use crate::platform::ai_tools::{self, AiTool, Done, Risk, address, arg, object, string};

/// The most bytes a card is made for.
const MOST: usize = 4096;
/// Instructions looked at beside a write to tell whether it is code.
const BESIDE: u32 = 4;
const TOOL: &str = "memory_patch";

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub space: String,
    pub address: u64,
    pub length: usize,
}

/// Why bytes were not put back.
#[derive(Debug)]
pub enum Problem {
    /// Something else wrote there since.
    Changed,
    Other(String),
}

pub fn bytes_of(hex: &str) -> Option<Vec<u8>> {
    let digits: String = hex
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '_')
        .collect();
    let digits = digits.strip_prefix("0x").unwrap_or(&digits);
    if digits.is_empty() || !digits.len().is_multiple_of(2) || !digits.is_ascii() {
        return None;
    }
    (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).ok())
        .collect()
}

pub fn hex_of(bytes: &[u8]) -> String {
    let list: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
    list.join(" ")
}

/// The debug protocol's id of a memory space as the emulators' MCP tools call it.
fn space_id(name: &str) -> String {
    match name.trim().to_ascii_lowercase().as_str() {
        "ee_virtual" => "ee".into(),
        "ram" => "ee-ram".into(),
        "spr" => "scratchpad".into(),
        "rom" => "bios".into(),
        "iop" => "iop-ram".into(),
        "gs" | "gs_local" => "gs-vram".into(),
        other => other.replace('_', "-"),
    }
}

/// Where an emulator's `write_memory` call writes. Its addresses are decimal without 0x (Studio's tools are hex), so
/// only Ps2Emulator's, known to be so, are read without one. None when this cannot tell for certain.
fn written(tool: &str, input: &Value, default: &str) -> Option<Place> {
    let tool = tool.rsplit("__").next()?;
    if !tool.ends_with("write_memory") {
        return None;
    }
    let address = match input.get("address")? {
        Value::Number(n) => n.as_u64()?,
        Value::String(s) => {
            let s = s.trim().replace('_', "");
            match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                Some(hex) => u64::from_str_radix(hex, 16).ok()?,
                None if tool.starts_with("ps2_") => s.parse().ok()?,
                None => return None,
            }
        }
        _ => return None,
    };
    let length = bytes_of(&arg(input, "hex")?)?.len();
    Some(Place {
        space: arg(input, "space").map_or_else(|| default.to_owned(), |s| space_id(&s)),
        address,
        length,
    })
}

/// Where a call about to run writes, when it is one to read around.
pub fn place(tool: &str, input: &Value, cx: &App) -> Option<Place> {
    let d = target::description(cx)?;
    written(tool, input, &code_space(cx))
        .filter(|p| p.length <= MOST && d.spaces.iter().any(|s| s.id == p.space))
}

/// Whether a tool tells what it changed itself.
pub fn tells(tool: &str) -> bool {
    tool == "mcp__studio__memory_patch"
}

/// What `memory_patch` answered: where, the bytes before and those after.
pub fn told(result: &str) -> Option<(Place, Vec<u8>, Vec<u8>)> {
    let line = |start: &str| result.lines().find_map(|l| l.strip_prefix(start));
    let (address, space) = line("Patched ")?.trim_end_matches('.').split_once(" in ")?;
    let before = bytes_of(line("before: ")?)?;
    let after = bytes_of(line("after: ")?)?;
    let place = Place {
        space: space.to_owned(),
        address: ai_tools::parse_hex(address)?,
        length: before.len(),
    };
    (before.len() == after.len()).then_some((place, before, after))
}

/// The bytes there now; None when any cannot be read.
pub async fn read(place: &Place, cx: &mut AsyncApp) -> Option<Vec<u8>> {
    let source = cx.update(|cx| Source::of(&place.space, cx))?;
    let r = source
        .read(&place.space, place.address, place.length as u64, cx)
        .await
        .ok()?;
    (r.unreadable.is_empty() && r.data.len() == place.length).then_some(r.data)
}

/// Writes `want` where `expected` is now, or whatever is there when `force`.
pub async fn put(
    place: &Place,
    expected: &[u8],
    want: Vec<u8>,
    force: bool,
    cx: &mut AsyncApp,
) -> Result<(), Problem> {
    let other = |e: &str| Problem::Other(e.to_owned());
    let source = cx
        .update(|cx| Source::of(&place.space, cx))
        .ok_or_else(|| other("No game is running."))?;
    let now = read(place, cx)
        .await
        .ok_or_else(|| other("That memory cannot be read now."))?;
    if !force && now != expected {
        return Err(Problem::Changed);
    }
    source
        .write(&place.space, place.address, want, cx)
        .await
        .map_err(Problem::Other)
}

/// The serial of the game running, else its title.
pub fn game(cx: &App) -> Option<String> {
    let g = target::description(cx)?.game.as_ref()?;
    [&g.serial, &g.title]
        .into_iter()
        .find(|s| !s.is_empty())
        .cloned()
}

async fn as_code(
    cx: &mut AsyncApp,
    cpu: &str,
    place: &Place,
    data: Vec<u8>,
) -> Option<Vec<pb::Instruction>> {
    let request = pb::DisassembleRequest {
        cpu: cpu.to_owned(),
        address: Some(pb::Address {
            space: place.space.clone(),
            address: place.address,
        }),
        count: (data.len() / 4) as u32,
        data,
        ..Default::default()
    };
    let answer = cx.update(|cx| memory_dump::disassemble(cx, request))?;
    let code = answer.await.ok()?.ok()?.into_inner().instructions;
    is_code(&code).then_some(code)
}

fn is_code(code: &[pb::Instruction]) -> bool {
    !code.is_empty()
        && !code
            .iter()
            .any(|i| i.flow == pb::InstructionFlow::Invalid as i32)
}

/// The bytes before and after as listings, when what is there is code: it decodes, and so does what is beside it.
async fn listings(
    cx: &mut AsyncApp,
    place: &Place,
    before: &[u8],
    after: &[u8],
) -> Option<(String, String)> {
    if !place.address.is_multiple_of(4) || !place.length.is_multiple_of(4) || place.length > 512 {
        return None;
    }
    let cpu = cx.update(|cx| {
        target::description(cx)?
            .cpus
            .iter()
            .find(|c| c.code_space == place.space)
            .map(|c| c.id.clone())
    })?;
    let count = BESIDE + (place.length / 4) as u32;
    let beside = around(cx, &cpu, &place.space, place.address, BESIDE, count)
        .await
        .ok()?;
    let end = place.address + place.length as u64;
    let beside: Vec<_> = beside
        .into_iter()
        .filter(|i| i.address < place.address || i.address >= end)
        .collect();
    // Zeroed memory decodes too, as nops.
    if !is_code(&beside) || beside.iter().all(|i| i.bytes.iter().all(|b| *b == 0)) {
        return None;
    }
    let old = as_code(cx, &cpu, place, before.to_vec()).await?;
    let new = as_code(cx, &cpu, place, after.to_vec()).await?;
    cx.update(|cx| {
        Some((
            listing(cx, &place.space, &old),
            listing(cx, &place.space, &new),
        ))
    })
}

/// A patch as the chat keeps it; None when nothing changed.
pub async fn record(
    place: Place,
    before: Vec<u8>,
    after: Vec<u8>,
    cx: &mut AsyncApp,
) -> Option<Value> {
    if before == after {
        return None;
    }
    let code = listings(cx, &place, &before, &after).await;
    let game = cx.update(|cx| game(cx));
    Some(json!({
        "kind": "patch", "space": place.space, "address": place.address, "game": game,
        "before": hex_of(&before), "after": hex_of(&after), "undone": false,
        "code": code.map(|(old, new)| json!([old, new])),
    }))
}

pub fn register(cx: &mut App) {
    ai_tools::register(
        cx,
        AiTool::new(
            TOOL,
            Risk::Write,
            "Changes the running game's memory once: instructions (code, one a line, assembled where they go) or bytes. Answers the bytes before and after; the user sees them side by side and can undo. For a change that must last (the game writes there again, or loads that code again) make a cheat instead.",
            object(
                json!({
                    "address": string("Where, hex."),
                    "code": string("Instructions, one a line."),
                    "bytes": string("Or the bytes, hex, in memory order: 00 00 02 24."),
                    "space": string("The memory space (default the console's code space)."),
                }),
                &["address"],
            ),
            |args, cx, done: Done| {
                let prepared = (|| {
                    let at = address(&args, "address")?;
                    let d = target::description(cx).ok_or("No game is running.")?;
                    let space = arg(&args, "space").unwrap_or_else(|| code_space(cx));
                    if !d.spaces.iter().any(|s| s.id == space) {
                        let known: Vec<_> = d.spaces.iter().map(|s| s.id.as_str()).collect();
                        return Err(format!("No space {space}; there are {}.", known.join(", ")));
                    }
                    let cpu = d
                        .cpus
                        .iter()
                        .find(|c| c.code_space == space)
                        .or(d.cpus.first())
                        .cloned()
                        .ok_or("The console names no CPU.")?;
                    let bytes = match (arg(&args, "bytes"), arg(&args, "code")) {
                        (Some(b), None) => Ok(bytes_of(&b).ok_or("bytes is not whole hex bytes.")?),
                        (None, Some(code)) => Err(code),
                        _ => return Err("Pass code or bytes, one of them.".into()),
                    };
                    Ok((at, space, cpu, bytes))
                })();
                let (at, space, cpu, bytes) = match prepared {
                    Ok(p) => p,
                    Err(e) => return done(Err(e), cx),
                };
                spawn_tool(cx, done, async move |cx| {
                    let bytes = match bytes {
                        Ok(b) => b,
                        Err(source) => assemble(cx, &cpu, at, source).await?,
                    };
                    if bytes.is_empty() || bytes.len() > MOST {
                        return Err(format!("A patch is 1 to {MOST} bytes."));
                    }
                    let place = Place {
                        space,
                        address: at,
                        length: bytes.len(),
                    };
                    let before = read(&place, cx).await.ok_or("Nothing readable is there.")?;
                    let source = cx
                        .update(|cx| Source::of(&place.space, cx))
                        .ok_or("No game is running.")?;
                    source.write(&place.space, at, bytes, cx).await?;
                    let after = read(&place, cx)
                        .await
                        .ok_or("It was written, but cannot be read back.")?;
                    Ok(format!(
                        "Patched {at:08X} in {}.\nbefore: {}\nafter: {}",
                        place.space,
                        hex_of(&before),
                        hex_of(&after)
                    ))
                });
            },
        ),
    );
}

async fn assemble(
    cx: &mut AsyncApp,
    cpu: &pb::Cpu,
    at: u64,
    source: String,
) -> Result<Vec<u8>, String> {
    let request = pb::AssembleRequest {
        isa: cpu.isa.clone(),
        address: at,
        source,
        ..Default::default()
    };
    let r = cx
        .update(|cx| memory_dump::assemble(cx, &cpu.id, request))
        .ok_or("No game is running.")?
        .await?
        .map_err(|s| cdp::describe(&s))?
        .into_inner();
    if r.errors.is_empty() {
        return Ok(r.data);
    }
    let errors: Vec<String> = r
        .errors
        .iter()
        .map(|e| format!("line {}: {}", e.line, e.message))
        .collect();
    Err(errors.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_where_an_emulators_tool_writes() {
        let w = |tool: &str, input: Value| written(tool, &input, "ee");
        let ps2 = "mcp__ps2emulator__ps2_write_memory";
        let place = |space: &str, address, length| {
            Some(Place {
                space: space.into(),
                address,
                length,
            })
        };
        assert_eq!(
            w(
                ps2,
                json!({"address": "0x30000", "hex": "50 53 32 00", "space": "ee_ram"})
            ),
            place("ee-ram", 0x30000, 4)
        );
        // Its addresses are decimal without 0x; another emulator's are not guessed at.
        let plain = json!({"address": "4096", "hex": "0001"});
        assert_eq!(w(ps2, plain.clone()), place("ee", 4096, 2));
        assert_eq!(w("mcp__x__nds_write_memory", plain), None);
        assert_eq!(w(ps2, json!({"address": "0x10", "hex": "123"})), None);
        assert_eq!(w("mcp__ps2emulator__ps2_read_memory", json!({})), None);
    }

    #[test]
    fn reads_what_the_patch_tool_told() {
        let (place, before, after) =
            told("Patched 00123460 in ee.\nbefore: 10 00 43 8C\nafter: 00 00 00 00").unwrap();
        assert_eq!((place.address, place.length), (0x123460, 4));
        assert_eq!(place.space, "ee");
        assert_eq!((before[0], after), (0x10, vec![0; 4]));
        assert_eq!(told("Not patched"), None);
    }
}
