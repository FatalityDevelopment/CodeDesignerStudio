//! Memory dumps (`web/src/contrib/console/memoryDump.ts`), read the way live memory is: opening one adds a CPU and a
//! memory space of its own to the console's description, and the calls for them are answered here: memory reads
//! and writes from and into the file, disassembly by the emulator's disassembler (through the running emulator when
//! there is one, else its `disasm` command), assembly by the running emulator. So Disassembly, Memory, the hex
//! strip, Go To and the Address Editor work on a dump as on the EE, with or without an emulator.
//!
//! Dumps are of MIPS code (the PS2's EE and IOP): fixed 4-byte instructions, little-endian.

use std::{
    future::Future,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    pin::Pin,
};

use gpui_kit::{App, Global};
use serde_json::{Value, json};

use super::{
    cdp::{self, Cdp, pb},
    target,
};
use crate::{base::storage, platform::configuration};

const INSTRUCTION: u64 = 4;
const STORED: &str = "console.dumps";

#[derive(Clone, Debug, PartialEq)]
pub struct Dump {
    /// The CPU's and the space's id: "dump-" and a hash of the path.
    pub id: String,
    pub path: String,
    /// The address of the file's first byte.
    pub base: u64,
    pub size: u64,
    /// The live CPU whose labels and disassembler it uses ("ee").
    pub like: String,
}

#[derive(Default)]
struct Dumps(Vec<Dump>);
impl Global for Dumps {}

/// A short stable id for a path.
pub fn dump_id(path: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for c in path.to_lowercase().chars() {
        h = (h ^ c as u32).wrapping_mul(0x0100_0193);
    }
    format!("dump-{h:08x}")
}

pub fn list(cx: &App) -> Vec<Dump> {
    cx.try_global::<Dumps>()
        .map(|d| d.0.clone())
        .unwrap_or_default()
}

pub fn any(cx: &App) -> bool {
    cx.try_global::<Dumps>().is_some_and(|d| !d.0.is_empty())
}

pub fn get(cx: &App, id: &str) -> Option<Dump> {
    cx.try_global::<Dumps>()?
        .0
        .iter()
        .find(|d| d.id == id)
        .cloned()
}

fn file_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned())
}

pub fn cpu_of(d: &Dump) -> pb::Cpu {
    pb::Cpu {
        id: d.id.clone(),
        name: format!("{} (dump)", file_name(&d.path)),
        isa: "mips-r5900".into(),
        big_endian: false,
        address_bits: 32,
        code_space: d.id.clone(),
        capabilities: vec!["code.disassemble".into(), "code.assemble".into()],
        ..Default::default()
    }
}

pub fn space_of(d: &Dump) -> pb::MemorySpace {
    pb::MemorySpace {
        id: d.id.clone(),
        name: format!("{} (dump)", file_name(&d.path)),
        kind: pb::SpaceKind::Memory as i32,
        size: d.size,
        base: d.base,
        writable: true,
        big_endian: false,
        cpus: vec![d.id.clone()],
        regions: vec![pb::Region {
            id: d.id.clone(),
            name: file_name(&d.path),
            start: d.base,
            length: d.size,
            kind: pb::RegionKind::Ram as i32,
            description: d.path.clone(),
            ..Default::default()
        }],
        watchable: false,
    }
}

/// The description the views see: the target's with the dumps' CPUs and spaces added (only the dumps' while no
/// emulator is connected; None with neither).
pub fn merge(
    real: Option<&pb::TargetDescription>,
    dumps: &[Dump],
) -> Option<pb::TargetDescription> {
    if dumps.is_empty() {
        return real.cloned();
    }
    let mut d = real.cloned().unwrap_or_default();
    d.cpus.extend(dumps.iter().map(cpu_of));
    d.spaces.extend(dumps.iter().map(space_of));
    Some(d)
}

fn publish(list: Vec<Dump>, cx: &mut App) {
    let stored: Vec<Value> = list
        .iter()
        .map(|d| json!({ "id": d.id, "path": d.path, "base": d.base, "size": d.size, "like": d.like }))
        .collect();
    storage::set(STORED, json!({ "list": stored }));
    cx.set_global(Dumps(list));
    target::remerge(cx);
}

/// Opens a dump (adding it if new) in Disassembly; `base` is its first byte's address (default 0, or where it was).
pub fn open(path: &Path, base: Option<u64>, like: &str, cx: &mut App) -> Result<Dump, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    let path = path.display().to_string();
    let id = dump_id(&path);
    let before = get(cx, &id);
    let d = Dump {
        id: id.clone(),
        path,
        base: base.or(before.map(|b| b.base)).unwrap_or(0),
        size,
        like: like.to_owned(),
    };
    let mut all: Vec<Dump> = list(cx).into_iter().filter(|x| x.id != id).collect();
    all.push(d.clone());
    publish(all, cx);
    Ok(d)
}

/// Where Disassembly starts in a dump: EE programs at 0x00100000, elsewhere its first byte.
pub fn start_address(d: &Dump) -> u64 {
    if d.base <= 0x10_0000 && d.base + d.size > 0x10_0000 {
        0x10_0000
    } else {
        d.base
    }
}

pub fn close(id: &str, cx: &mut App) {
    let all = list(cx).into_iter().filter(|d| d.id != id).collect();
    publish(all, cx);
}

/// Restores the dumps open last time (the files that still exist).
pub fn restore(cx: &mut App) {
    let Some(stored) = storage::get(STORED) else {
        return;
    };
    let kept: Vec<Dump> = stored["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| {
            let path = d["path"].as_str()?.to_owned();
            let size = std::fs::metadata(&path).ok()?.len();
            Some(Dump {
                id: d["id"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| dump_id(&path)),
                base: d["base"].as_u64().unwrap_or(0),
                like: d["like"].as_str().unwrap_or("ee").to_owned(),
                size,
                path,
            })
        })
        .collect();
    if !kept.is_empty() {
        publish(kept, cx);
    }
}

/// Reads `length` bytes at `address`; bytes outside the file are reported unreadable.
pub fn read(d: &Dump, address: u64, length: u64) -> pb::ReadMemoryReply {
    let mut data = vec![0u8; length as usize];
    let mut unreadable = Vec::new();
    let from = address.max(d.base);
    let to = (address + length).min(d.base + d.size);
    if from > address {
        unreadable.push(pb::ByteSpan {
            offset: 0,
            length: length.min(from - address),
        });
    }
    if to > from {
        let got = std::fs::File::open(&d.path)
            .and_then(|mut f| {
                f.seek(SeekFrom::Start(from - d.base))?;
                let mut buf = vec![0u8; (to - from) as usize];
                let mut n = 0;
                while n < buf.len() {
                    match f.read(&mut buf[n..])? {
                        0 => break,
                        k => n += k,
                    }
                }
                buf.truncate(n);
                Ok(buf)
            })
            .unwrap_or_default();
        let at = (from - address) as usize;
        data[at..at + got.len()].copy_from_slice(&got);
        if (got.len() as u64) < to - from {
            unreadable.push(pb::ByteSpan {
                offset: from - address + got.len() as u64,
                length: to - from - got.len() as u64,
            });
        }
    }
    if to < address + length {
        let at = to.saturating_sub(address);
        unreadable.push(pb::ByteSpan {
            offset: at,
            length: length - at,
        });
    }
    pb::ReadMemoryReply { data, unreadable }
}

pub fn write(d: &Dump, address: u64, data: &[u8]) -> Result<(), String> {
    if address < d.base || address + data.len() as u64 > d.base + d.size {
        return Err("That is outside the dump.".into());
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .open(&d.path)
        .map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(address - d.base))
        .and_then(|_| f.write_all(data))
        .map_err(|e| e.to_string())
}

const CALLS: [&str; 6] = ["jal", "jalr", "bltzal", "bgezal", "bltzall", "bgezall"];

/// An instruction from the disassembler's text, classified as the emulator's debug server does.
pub fn instruction_of(address: u64, word: u32, text: &str, after_branch: bool) -> pb::Instruction {
    use pb::InstructionFlow as F;
    let text = text.trim();
    let (mnemonic, operands) = match text.split_once(char::is_whitespace) {
        Some((m, o)) => (m.to_owned(), o.trim().to_owned()),
        None => (text.to_owned(), String::new()),
    };
    let flow = if CALLS.contains(&mnemonic.as_str()) {
        F::Call
    } else if (mnemonic == "jr" && operands == "ra") || mnemonic == "eret" {
        F::Return
    } else if mnemonic == "j" || mnemonic == "jr" {
        F::Jump
    } else if mnemonic == "syscall" {
        F::Syscall
    } else if mnemonic == ".word" {
        F::Invalid
    } else if mnemonic.starts_with('b') && mnemonic != "break" {
        F::Branch
    } else {
        F::Normal
    };
    let last = operands.rsplit(", ").next().unwrap_or("");
    let target = matches!(flow, F::Branch | F::Call | F::Jump)
        .then(|| {
            last.strip_prefix("0x")
                .and_then(|h| u64::from_str_radix(h, 16).ok())
        })
        .flatten();
    pb::Instruction {
        address,
        bytes: word.to_le_bytes().to_vec(),
        mnemonic,
        operands,
        text: text.to_owned(),
        target,
        flow: flow as i32,
        in_delay_slot: after_branch,
        hint: String::new(),
    }
}

fn has_delay_slot(i: &pb::Instruction) -> bool {
    use pb::InstructionFlow as F;
    [F::Branch, F::Call, F::Jump, F::Return]
        .iter()
        .any(|f| *f as i32 == i.flow)
        && i.mnemonic != "eret"
}

/// The emulator program, for disassembling without one running: the PS2 pack's emulator, else the setting.
fn emulator_program(cx: &App) -> Option<String> {
    crate::contrib::packs::active(cx)
        .iter()
        .filter(|p| p.console_id == "ps2")
        .flat_map(|p| p.emulators.clone())
        .map(|e| crate::contrib::packs::effective_path(cx, &e))
        .find(|p| !p.trim().is_empty())
        .or_else(|| {
            Some(configuration::get_string(cx, "ps2Emulator.path").to_string())
                .filter(|p| !p.trim().is_empty())
        })
}

/// `<program> disasm <file> --offset --length --at --json`: the emulator's own disassembler on the file.
fn run_disasm(
    program: &str,
    d: &Dump,
    address: u64,
    length: u64,
) -> Result<Vec<pb::Instruction>, String> {
    let hex = |n: u64| format!("0x{n:x}");
    let mut command = std::process::Command::new(program);
    command.args([
        "disasm",
        &d.path,
        "--offset",
        &hex(address - d.base),
        "--length",
        &hex(length),
        "--at",
        &hex(address & 0xffff_ffff),
        "--json",
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let out = command.output().map_err(|e| format!("{program}: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let lines: Option<Vec<Value>> = text
        .trim()
        .starts_with('[')
        .then(|| serde_json::from_str(text.trim()).ok())
        .flatten();
    let Some(lines) = lines else {
        let detail = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        let detail = if detail.is_empty() {
            "no output".to_owned()
        } else {
            detail
        };
        let lower = detail.to_lowercase();
        return Err(
            if lower.contains("unknown command") || lower.contains("usage") {
                format!(
                    "This emulator cannot disassemble files (no `disasm` command; update it): {detail}"
                )
            } else {
                format!("Disassembling failed: {detail}")
            },
        );
    };
    let mut after = false;
    Ok(lines
        .iter()
        .map(|l| {
            let i = instruction_of(
                l["address"].as_u64().unwrap_or(0),
                l["word"].as_u64().unwrap_or(0) as u32,
                l["text"].as_str().unwrap_or(""),
                after,
            );
            after = has_delay_slot(&i);
            i
        })
        .collect())
}

/// A reply as the CDP client gives it: a transport failure, or the call's status or reply.
pub type Answer<T> =
    Pin<Box<dyn Future<Output = Result<Result<tonic::Response<T>, tonic::Status>, String>>>>;

fn ready<T: 'static>(r: Result<T, tonic::Status>) -> Answer<T> {
    Box::pin(async move { Ok(r.map(tonic::Response::new)) })
}

/// Code.Disassemble, answered for a dump or sent to the emulator.
pub fn disassemble(
    cx: &App,
    request: pb::DisassembleRequest,
) -> Option<Answer<pb::DisassembleReply>> {
    let Some(d) = get(cx, &request.cpu) else {
        let conn = target::connection(cx)?;
        return Some(Box::pin(cdp::run(async move {
            conn.code_client().disassemble(request).await
        })));
    };
    let at = request
        .address
        .as_ref()
        .map(|a| a.address)
        .unwrap_or(d.base);
    let connected =
        target::connection(cx).filter(|_| target::is_connected(cx) && !d.like.is_empty());
    // With the emulator running: its debug server, given the bytes.
    let via =
        |conn: Cdp, address: u64, data: Vec<u8>, like: String| -> Answer<pb::DisassembleReply> {
            let request = pb::DisassembleRequest {
                cpu: like.clone(),
                address: Some(pb::Address {
                    space: like,
                    address,
                }),
                data,
                count: request.count,
                hints: request.hints,
                ..Default::default()
            };
            Box::pin(cdp::run(async move {
                conn.code_client().disassemble(request).await
            }))
        };
    if !request.data.is_empty() {
        return Some(match connected {
            Some(conn) => via(conn, at, request.data.clone(), d.like.clone()),
            None => ready(Err(tonic::Status::unimplemented(
                "Disassembling these bytes needs the emulator running.",
            ))),
        });
    }
    let before = u64::from(request.before);
    let count = u64::from(request.count.max(1));
    let aligned = at - at % INSTRUCTION;
    let start = d.base.max(aligned.saturating_sub(before * INSTRUCTION));
    let end = (d.base + d.size).min(aligned + count * INSTRUCTION);
    if end <= start {
        return Some(ready(Ok(pb::DisassembleReply::default())));
    }
    if let Some(conn) = connected {
        let data = read(&d, start, end - start).data;
        return Some(via(conn, start, data, d.like.clone()));
    }
    let Some(program) = emulator_program(cx) else {
        return Some(ready(Err(tonic::Status::failed_precondition(
            "No emulator to disassemble with: set Ps2Emulator's path in Settings.",
        ))));
    };
    let task = cx
        .background_executor()
        .spawn(async move { run_disasm(&program, &d, start, end - start) });
    Some(Box::pin(async move {
        Ok(task
            .await
            .map(|instructions| tonic::Response::new(pb::DisassembleReply { instructions }))
            .map_err(tonic::Status::unavailable))
    }))
}

/// Code.Assemble for `cpu`: a dump's goes to the CPU it is like, on the running emulator.
pub fn assemble(
    cx: &App,
    cpu: &str,
    request: pb::AssembleRequest,
) -> Option<Answer<pb::AssembleReply>> {
    if get(cx, cpu).is_some() && !target::is_connected(cx) {
        return Some(ready(Err(tonic::Status::unimplemented(
            "Assembling without the emulator running does not apply to a memory dump.",
        ))));
    }
    let conn = target::connection(cx)?;
    Some(Box::pin(cdp::run(async move {
        conn.code_client().assemble(request).await
    })))
}

/// Memory.Read, answered for a dump or sent to the emulator (failures logged, as `target::call` does).
pub fn read_memory(
    cx: &mut App,
    request: pb::ReadMemoryRequest,
    then: impl FnOnce(pb::ReadMemoryReply, &mut App) + 'static,
) {
    let range = request.range.clone().unwrap_or_default();
    match get(cx, &range.space) {
        // Answered after the caller's update ends, as a call's reply would be.
        Some(d) => {
            let reply = read(&d, range.address, range.length);
            cx.defer(move |cx| then(reply, cx));
        }
        None => target::call(
            cx,
            "Memory.Read",
            |c| async move { c.memory_client().read(request).await },
            then,
        ),
    }
}

/// Memory.Write, into a dump's file or to the emulator.
pub fn write_memory(
    cx: &mut App,
    request: pb::WriteMemoryRequest,
    then: impl FnOnce(&mut App) + 'static,
) {
    let address = request.address.clone().unwrap_or_default();
    match get(cx, &address.space) {
        Some(d) => match write(&d, address.address, &request.data) {
            Ok(()) => cx.defer(then),
            Err(e) => target::log(cx, format!("[error] Memory.Write: {e}")),
        },
        None => target::call(
            cx,
            "Memory.Write",
            |c| async move { c.memory_client().write(request).await },
            move |_, cx| then(cx),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dump_of(bytes: &[u8], base: u64) -> (Dump, std::path::PathBuf) {
        let path =
            std::env::temp_dir().join(format!("cds-dump-test-{}-{base}.bin", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        let p = path.display().to_string();
        (
            Dump {
                id: dump_id(&p),
                path: p,
                base,
                size: bytes.len() as u64,
                like: "ee".into(),
            },
            path,
        )
    }

    #[test]
    fn reads_inside_and_reports_outside_the_file() {
        let (d, path) = dump_of(&[1, 2, 3, 4], 0x100);
        let r = read(&d, 0xfe, 8);
        assert_eq!(r.data, [0, 0, 1, 2, 3, 4, 0, 0]);
        assert_eq!(
            r.unreadable,
            [
                pb::ByteSpan {
                    offset: 0,
                    length: 2
                },
                pb::ByteSpan {
                    offset: 6,
                    length: 2
                }
            ]
        );
        write(&d, 0x101, &[9, 9]).unwrap();
        assert_eq!(read(&d, 0x100, 4).data, [1, 9, 9, 4]);
        assert!(write(&d, 0x103, &[0, 0]).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn classifies_instructions_as_the_debug_server_does() {
        use pb::InstructionFlow as F;
        let i = instruction_of(0x100, 0x0c00_0040, "jal 0x00100100", false);
        assert_eq!((i.flow, i.target), (F::Call as i32, Some(0x100100)));
        assert!(has_delay_slot(&i));
        assert_eq!(instruction_of(0, 0, "jr ra", false).flow, F::Return as i32);
        assert_eq!(
            instruction_of(0, 0, "beq v0, zero, 0x20", false).target,
            Some(0x20)
        );
        assert_eq!(instruction_of(0, 0, "break", false).flow, F::Normal as i32);
        assert!(instruction_of(0, 0, "nop", true).in_delay_slot);
        assert_eq!(dump_id("C:\\A.bin"), dump_id("c:\\a.BIN"));
    }

    #[test]
    fn adds_dumps_to_the_description() {
        let (d, path) = dump_of(&[0; 8], 0);
        assert!(merge(None, &[]).is_none());
        let m = merge(None, std::slice::from_ref(&d)).unwrap();
        assert_eq!((m.cpus.len(), m.spaces.len()), (1, 1));
        assert_eq!(m.cpus[0].code_space, d.id);
        let _ = std::fs::remove_file(path);
    }
}
