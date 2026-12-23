//! Claude's code tools (the old bridge's disassemble, decompile_to_cds, callgraph_* and get_strings tools): the
//! running game's code read with Studio's names on it (labels, symbols, the console's own), who calls a function and
//! what it calls, a stretch of code as a CDS script to edit, text in memory, and a value across the snapshots.
//! Every console: they go through the debug protocol's Code and Memory services and the target's description.

use std::{collections::BTreeMap, fmt::Write as _};

use gpui_kit::{App, AsyncApp};
use serde_json::{Value, json};

use super::{
    ai_labels::code_space,
    cdp::{self, pb},
    disasm_search, labels, memory_dump, snapshots, target,
};
use crate::platform::ai_tools::{
    self, AiTool, Done, Risk, address, arg, count, number, object, string,
};

/// The CPU a tool reads code as (named, else the console's first) and its code space.
fn cpu_of(cx: &App, args: &Value) -> Result<(String, String), String> {
    let d = target::description(cx).ok_or("No game is running: start it, or open a dump.")?;
    let cpu = match arg(args, "cpu") {
        Some(id) => d
            .cpus
            .iter()
            .find(|c| c.id.eq_ignore_ascii_case(&id))
            .ok_or_else(|| {
                format!(
                    "No CPU {id}; this console has {}.",
                    d.cpus
                        .iter()
                        .map(|c| c.id.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?,
        None => d.cpus.first().ok_or("The console names no CPU.")?,
    };
    Ok((cpu.id.clone(), cpu.code_space.clone()))
}

/// What an address is called ("sceCdRead+0x14"), when a label at most 4 KB below names it (as Disassembly names
/// branch targets).
pub(super) fn name_at(cx: &App, space: &str, address: u64) -> Option<String> {
    let mapped = target::description(cx)
        .map(|d| labels::label_address(d, space, address))
        .unwrap_or(address);
    let (l, offset) = labels::labels(cx)?.near(space, mapped, 0x1000)?;
    Some(labels::label_text(l, offset))
}

/// Exactly the label at an address.
pub(super) fn label_exactly(cx: &App, space: &str, address: u64) -> Option<String> {
    name_at(cx, space, address).filter(|n| !n.contains('+'))
}

async fn disassemble(
    cx: &mut AsyncApp,
    cpu: String,
    space: String,
    at: u64,
    count: u32,
) -> Result<Vec<pb::Instruction>, String> {
    let request = pb::DisassembleRequest {
        cpu,
        address: Some(pb::Address { space, address: at }),
        count,
        ..Default::default()
    };
    answered(cx, request).await
}

/// The code around `at`: `before` instructions and `count` from it on, with what the emulator says they do with the
/// values now when it can tell.
pub(super) async fn around(
    cx: &mut AsyncApp,
    cpu: &str,
    space: &str,
    at: u64,
    before: u32,
    count: u32,
) -> Result<Vec<pb::Instruction>, String> {
    let hints = cx.update(|cx| super::disassembly::has_capability(cx, "code.hints", Some(cpu)));
    let request = pb::DisassembleRequest {
        cpu: cpu.to_owned(),
        address: Some(pb::Address {
            space: space.to_owned(),
            address: at,
        }),
        count,
        before,
        hints: if hints {
            pb::HintLevel::Full
        } else {
            pb::HintLevel::None
        } as i32,
        ..Default::default()
    };
    answered(cx, request).await
}

async fn answered(
    cx: &mut AsyncApp,
    request: pb::DisassembleRequest,
) -> Result<Vec<pb::Instruction>, String> {
    let answer = cx
        .update(|cx| memory_dump::disassemble(cx, request))
        .ok_or("No game is running: start it, or open a dump.")?;
    match answer.await {
        Ok(Ok(r)) => Ok(r.into_inner().instructions),
        Ok(Err(s)) => Err(cdp::describe(&s)),
        Err(e) => Err(e),
    }
}

/// A function's instructions: from `at` to its return (and the delay slot after), at most `limit`.
async fn function(
    cx: &mut AsyncApp,
    cpu: String,
    space: String,
    at: u64,
    limit: u32,
) -> Result<Vec<pb::Instruction>, String> {
    let all = disassemble(cx, cpu, space, at, limit).await?;
    let mut out = Vec::new();
    let mut ending = false;
    for i in all {
        let done = ending && i.in_delay_slot;
        if ending && !i.in_delay_slot {
            break;
        }
        ending |= i.flow == pb::InstructionFlow::Return as i32;
        out.push(i);
        if done {
            break;
        }
    }
    Ok(out)
}

fn is_call(i: &pb::Instruction) -> bool {
    i.flow == pb::InstructionFlow::Call as i32
}

/// Where a function's calls go, each once, in order.
fn callees(code: &[pb::Instruction]) -> Vec<u64> {
    let mut out = Vec::new();
    for t in code.iter().filter(|i| is_call(i)).filter_map(|i| i.target) {
        if !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// A listing line: address, label, instruction, and what its target is called.
pub(super) fn listing(cx: &App, space: &str, code: &[pb::Instruction]) -> String {
    let mut out = String::new();
    for i in code {
        if let Some(l) = label_exactly(cx, space, i.address) {
            let _ = writeln!(out, "{l}:");
        }
        let text = format!("{} {}", i.mnemonic, i.operands);
        let _ = write!(out, "  {:08X}  {:<36}", i.address, text.trim());
        if let Some(name) = i.target.and_then(|t| name_at(cx, space, t)) {
            let _ = write!(out, " ; {name}");
        }
        if !i.hint.is_empty() {
            let _ = write!(out, " ; {}", i.hint);
        }
        // Nothing after it: the padding is only for what follows.
        out.truncate(out.trim_end().len());
        out.push('\n');
    }
    out
}

/// A label CDS accepts: letters, digits and _.
fn cds_name(name: &str) -> String {
    let n: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if n.starts_with(|c: char| c.is_ascii_digit()) {
        format!("_{n}")
    } else {
        n
    }
}

/// Code as a CDS script that writes it back where it was: `address $...`, one instruction a line, and a label for
/// every branch target inside the stretch (named as the game's labels name them, else L_<address>).
pub fn to_cds(code: &[pb::Instruction], name: impl Fn(u64) -> Option<String>) -> String {
    let Some(first) = code.first() else {
        return String::new();
    };
    let inside = |t: u64| code.iter().any(|i| i.address == t);
    let mut targets: BTreeMap<u64, String> = BTreeMap::new();
    for t in code.iter().filter_map(|i| i.target).filter(|t| inside(*t)) {
        let n = name(t)
            .map(|n| cds_name(&n))
            .unwrap_or_else(|| format!("L_{t:08X}"));
        targets.insert(t, n);
    }
    let mut out = format!("address ${:08X}\n", first.address);
    for i in code {
        if let Some(n) = targets.get(&i.address) {
            let _ = writeln!(out, "{n}:");
        }
        let mut operands = i.operands.trim().to_owned();
        if let Some(n) = i.target.and_then(|t| targets.get(&t)) {
            // The target is the last operand: write the label in its place.
            operands = match operands.rfind(',') {
                Some(p) => format!("{}, :{n}", operands[..p].trim_end()),
                None => format!(":{n}"),
            };
        }
        let _ = writeln!(out, "{} {}", i.mnemonic, operands);
    }
    out.lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

/// Printable runs of at least `min` bytes: (offset, text).
pub fn strings(data: &[u8], min: usize) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, &b) in data.iter().chain(std::iter::once(&0)).enumerate() {
        let printable = (0x20..0x7f).contains(&b) || b == b'\t';
        match (printable, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                if i - s >= min {
                    out.push((s, String::from_utf8_lossy(&data[s..i]).into_owned()));
                }
                start = None;
            }
            _ => {}
        }
    }
    out
}

/// Reads `length` bytes in pieces the debug server takes.
async fn read(cx: &mut AsyncApp, space: String, at: u64, length: u64) -> Result<Vec<u8>, String> {
    const PIECE: u64 = 1 << 20;
    let conn = cx
        .update(|cx| target::connection(cx))
        .ok_or("No emulator is connected.")?;
    let mut data = Vec::with_capacity(length as usize);
    let mut done = 0;
    while done < length {
        let n = PIECE.min(length - done);
        let request = pb::ReadMemoryRequest {
            range: Some(pb::AddressRange {
                space: space.clone(),
                address: at + done,
                length: n,
            }),
            peek: true,
        };
        let c = conn.clone();
        match cdp::run(async move { c.memory_client().read(request).await }).await {
            Ok(Ok(r)) => {
                let mut bytes = r.into_inner().data;
                bytes.resize(n as usize, 0);
                data.extend_from_slice(&bytes);
            }
            Ok(Err(s)) => return Err(cdp::describe(&s)),
            Err(e) => return Err(e),
        }
        done += n;
    }
    Ok(data)
}

/// Runs an async tool body and answers with what it gives.
pub(super) fn spawn_tool(
    cx: &mut App,
    done: Done,
    body: impl AsyncFnOnce(&mut AsyncApp) -> Result<String, String> + 'static,
) {
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = body(cx).await;
        cx.update(|cx| done(result, cx));
    })
    .detach();
}

fn cpu_prop() -> Value {
    string("The CPU (default the console's first: ee on a PS2, arm9 on a DS).")
}

pub fn register(cx: &mut App) {
    ai_tools::register(
        cx,
        AiTool::new(
            "code_listing",
            Risk::Read,
            "Disassembles the running game's code (or an open dump) with Studio's names on it: each label line, then address, instruction, and what its target is called. Read a function with function: true (to its return).",
            object(
                json!({
                    "address": string("Where to start, hex."),
                    "count": number("Instructions (default 32, at most 400)."),
                    "function": ai_tools::boolean("Read to the function's return instead of count (at most 400)."),
                    "cpu": cpu_prop(),
                }),
                &["address"],
            ),
            |args, cx, done: Done| {
                let (at, (cpu, space)) =
                    match address(&args, "address").and_then(|a| Ok((a, cpu_of(cx, &args)?))) {
                        Ok(v) => v,
                        Err(e) => return done(Err(e), cx),
                    };
                let n = count(&args, "count", 32).clamp(1, 400) as u32;
                let whole = ai_tools::flag(&args, "function") == Some(true);
                spawn_tool(cx, done, async move |cx| {
                    let code = if whole {
                        function(cx, cpu, space.clone(), at, 400).await?
                    } else {
                        disassemble(cx, cpu, space.clone(), at, n).await?
                    };
                    Ok(cx.update(|cx| {
                        let big_endian = target::description(cx)
                            .and_then(|d| d.cpus.iter().find(|c| c.code_space == space))
                            .is_some_and(|c| c.big_endian);
                        let code = super::data_formats::apply(cx, &space, big_endian, code);
                        listing(cx, &space, &code)
                    }))
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "code_to_cds",
            Risk::Read,
            "A stretch of the game's code as a Code Designer Script that writes it back where it is: address $..., one instruction a line, and a label for each branch target inside it. Edit it and compile with cheat_compile to make a patch. Reads to the function's return unless count is given.",
            object(
                json!({
                    "address": string("Where to start, hex."),
                    "count": number("Instructions (default: to the function's return; at most 400)."),
                    "cpu": cpu_prop(),
                }),
                &["address"],
            ),
            |args, cx, done: Done| {
                let (at, (cpu, space)) =
                    match address(&args, "address").and_then(|a| Ok((a, cpu_of(cx, &args)?))) {
                        Ok(v) => v,
                        Err(e) => return done(Err(e), cx),
                    };
                let n = args
                    .get("count")
                    .map(|_| count(&args, "count", 32).clamp(1, 400) as u32);
                spawn_tool(cx, done, async move |cx| {
                    let code = match n {
                        Some(n) => disassemble(cx, cpu, space.clone(), at, n).await?,
                        None => function(cx, cpu, space.clone(), at, 400).await?,
                    };
                    Ok(cx.update(|cx| to_cds(&code, |t| label_exactly(cx, &space, t))))
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "code_callers",
            Risk::Read,
            "Who calls or branches to an address (a function, usually): each place in the code around it, with the function it is in. Searches the memory region holding the address.",
            object(
                json!({
                    "address": string("The function's address, hex."),
                    "cpu": cpu_prop(),
                    "limit": number("At most this many (default 100)."),
                }),
                &["address"],
            ),
            |args, cx, done: Done| {
                let (at, (cpu, space)) =
                    match address(&args, "address").and_then(|a| Ok((a, cpu_of(cx, &args)?))) {
                        Ok(v) => v,
                        Err(e) => return done(Err(e), cx),
                    };
                let limit = count(&args, "limit", 100).clamp(1, 2000) as u32;
                let prepared = (|| {
                    let d = target::description(cx).ok_or("No game is running.")?;
                    if !target::has_capability(cx, "code.search") {
                        return Err("This emulator cannot search code (no code.search).".to_owned());
                    }
                    let (start, length, _) = disasm_search::search_range(d, &space, at)
                        .ok_or("Nothing searchable holds this address.")?;
                    let conn = target::connection(cx).ok_or("No emulator is connected.")?;
                    Ok((conn, start, length))
                })();
                let (conn, start, length) = match prepared {
                    Ok(p) => p,
                    Err(e) => return done(Err(e), cx),
                };
                spawn_tool(cx, done, async move |cx| {
                    let request = pb::CodeSearchRequest {
                        cpu: cpu.clone(),
                        range: Some(pb::AddressRange {
                            space: space.clone(),
                            address: start,
                            length,
                        }),
                        targets: vec![pb::AddressRange {
                            space: space.clone(),
                            address: at,
                            length: 4,
                        }],
                        limit,
                        ..Default::default()
                    };
                    let reply = cdp::run(async move { conn.code_client().search(request).await })
                        .await?
                        .map_err(|s| cdp::describe(&s))?
                        .into_inner();
                    let name = cx
                        .update(|cx| name_at(cx, &space, at))
                        .unwrap_or_else(|| format!("{at:08X}"));
                    if reply.addresses.is_empty() {
                        return Ok(format!(
                            "Nothing calls {name} in {start:08X}-{:08X}.",
                            start + length - 1
                        ));
                    }
                    let mut out = format!("{} places go to {name}:\n", reply.addresses.len());
                    for a in &reply.addresses {
                        let code = disassemble(cx, cpu.clone(), space.clone(), *a, 1)
                            .await
                            .unwrap_or_default();
                        let text = code
                            .first()
                            .map(|i| format!("{} {}", i.mnemonic, i.operands))
                            .unwrap_or_default();
                        let within = cx
                            .update(|cx| name_at(cx, &space, *a))
                            .map(|n| format!(" in {n}"))
                            .unwrap_or_default();
                        let _ = writeln!(out, "  {a:08X}  {:<32}{within}", text.trim());
                    }
                    if reply.truncated {
                        out.push_str("(more: raise limit)\n");
                    }
                    Ok(out)
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "code_callgraph",
            Risk::Read,
            "What a function calls, and what those call, depth levels down (each function read to its return), with Studio's names: the shape of a subsystem at a glance.",
            object(
                json!({
                    "address": string("The function's address, hex."),
                    "depth": number("Levels (default 2, at most 4)."),
                    "cpu": cpu_prop(),
                }),
                &["address"],
            ),
            |args, cx, done: Done| {
                let (at, (cpu, space)) =
                    match address(&args, "address").and_then(|a| Ok((a, cpu_of(cx, &args)?))) {
                        Ok(v) => v,
                        Err(e) => return done(Err(e), cx),
                    };
                let depth = count(&args, "depth", 2).clamp(1, 4) as usize;
                spawn_tool(cx, done, async move |cx| {
                    let mut out = String::new();
                    let mut seen: Vec<u64> = Vec::new();
                    // (function, level), depth first.
                    let mut stack = vec![(at, 0usize)];
                    let mut read = 0;
                    while let Some((f, level)) = stack.pop() {
                        let name = cx
                            .update(|cx| name_at(cx, &space, f))
                            .unwrap_or_else(|| format!("sub_{f:08X}"));
                        let again = seen.contains(&f);
                        let _ = writeln!(
                            out,
                            "{}{f:08X} {name}{}",
                            "  ".repeat(level),
                            if again { " (above)" } else { "" }
                        );
                        if again || level >= depth || read >= 200 {
                            continue;
                        }
                        seen.push(f);
                        read += 1;
                        let code = function(cx, cpu.clone(), space.clone(), f, 400)
                            .await
                            .unwrap_or_default();
                        for c in callees(&code).into_iter().rev() {
                            stack.push((c, level + 1));
                        }
                    }
                    Ok(out)
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "code_strings",
            Risk::Read,
            "Text in the game's memory: printable runs of at least min characters in a range, with their addresses and any label there. Finds menus, debug messages and file names to start from.",
            object(
                json!({
                    "address": string("Where to start, hex."),
                    "length": number("Bytes to read (at most 16 MiB)."),
                    "min": number("Shortest string (default 6)."),
                    "query": string("Only strings containing this (case ignored)."),
                    "space": string("The memory space (default the console's code space)."),
                    "limit": number("At most this many (default 200)."),
                }),
                &["address", "length"],
            ),
            |args, cx, done: Done| {
                let at = match address(&args, "address") {
                    Ok(a) => a,
                    Err(e) => return done(Err(e), cx),
                };
                let length = count(&args, "length", 0x10000).clamp(1, 16 << 20);
                let min = count(&args, "min", 6).max(2) as usize;
                let limit = count(&args, "limit", 200) as usize;
                let query = arg(&args, "query").map(|q| q.to_lowercase());
                let space = arg(&args, "space").unwrap_or_else(|| code_space(cx));
                spawn_tool(cx, done, async move |cx| {
                    let data = read(cx, space.clone(), at, length).await?;
                    let found: Vec<(usize, String)> = strings(&data, min)
                        .into_iter()
                        .filter(|(_, s)| {
                            query.as_ref().is_none_or(|q| s.to_lowercase().contains(q))
                        })
                        .collect();
                    if found.is_empty() {
                        return Ok("No strings found.".into());
                    }
                    let total = found.len();
                    let mut out = format!("{total} strings:\n");
                    for (offset, s) in found.into_iter().take(limit) {
                        let a = at + offset as u64;
                        let label = cx
                            .update(|cx| label_exactly(cx, &space, a))
                            .map(|l| format!(" [{l}]"))
                            .unwrap_or_default();
                        let shown: String = s.chars().take(120).collect();
                        let _ = writeln!(out, "  {a:08X}{label}  \"{shown}\"");
                    }
                    if total > limit {
                        let _ = writeln!(
                            out,
                            "({} more: narrow with query or raise limit)",
                            total - limit
                        );
                    }
                    Ok(out)
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "code_value_history",
            Risk::Read,
            "The 4 bytes at an address in every memory snapshot of the game Studio keeps, oldest first: watch a value change across saves without scanning again.",
            object(
                json!({
                    "address": string("The address, hex."),
                    "space": string("The memory space the snapshots hold it in (default the first one they hold, as ee-ram on a PS2)."),
                }),
                &["address"],
            ),
            |args, cx| {
                let at = address(args, "address")? & !3;
                let serial = target::description(cx)
                    .and_then(|d| d.game.as_ref())
                    .map(|g| g.serial.clone());
                let folder = snapshots::game_folder(
                    &snapshots::root(crate::contrib::files::folder(cx).as_deref()),
                    serial.as_deref(),
                );
                let list = snapshots::list(&folder);
                if list.is_empty() {
                    return Ok("This game has no snapshots: take some in Snapshots first.".into());
                }
                let space = arg(args, "space").unwrap_or_else(|| {
                    list.iter()
                        .flat_map(|s| s.regions.iter())
                        .find(|r| at >= r.address && at + 4 <= r.address + r.length)
                        .map(|r| r.space.clone())
                        .unwrap_or_default()
                });
                let rows = snapshots::address_history(&list, &space, at, 4);
                if rows.is_empty() {
                    return Ok(format!("No snapshot holds {at:08X} in {space}."));
                }
                let mut out = format!("{at:08X} in {space}, oldest first:\n");
                for (s, data) in rows {
                    let v = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                    let _ = writeln!(
                        out,
                        "  {}  {}  {v:08X} ({v}, {})",
                        snapshots::local_stamp(s.taken),
                        s.name,
                        f32::from_bits(v)
                    );
                }
                Ok(out)
            },
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ins(address: u64, mnemonic: &str, operands: &str, target: Option<u64>) -> pb::Instruction {
        pb::Instruction {
            address,
            mnemonic: mnemonic.into(),
            operands: operands.into(),
            target,
            ..Default::default()
        }
    }

    #[test]
    fn writes_code_back_as_cds_with_labels_for_targets_inside() {
        let code = [
            ins(0x100000, "addiu", "t0, zero, 5", None),
            ins(0x100004, "beq", "t0, zero, 0x0010000c", Some(0x10000c)),
            ins(0x100008, "jal", "0x00200000", Some(0x200000)),
            ins(0x10000c, "jr", "ra", None),
        ];
        let cds = to_cds(&code, |_| None);
        assert_eq!(
            cds,
            "address $00100000\naddiu t0, zero, 5\nbeq t0, zero, :L_0010000C\njal 0x00200000\nL_0010000C:\njr ra\n"
        );
        let named = to_cds(&code, |t| (t == 0x10000c).then(|| "done here".into()));
        assert!(named.contains("beq t0, zero, :done_here\n") && named.contains("\ndone_here:\n"));
    }

    #[test]
    fn finds_strings_of_a_least_length() {
        let data = b"\x00\x01Hello world\x00ab\x00MENU_START";
        assert_eq!(
            strings(data, 4),
            vec![(2, "Hello world".into()), (17, "MENU_START".into())]
        );
    }
}
