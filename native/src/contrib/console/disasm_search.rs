//! What the Disassembly editor's search finds, as Code Designer's search panel (`disasmSearch.ts` and
//! `disasmSearchRun.ts`): byte patterns ("0x12 34 ?? CD"), strings, instructions that refer to an address, and text or
//! regular expressions in the listing. Memory modes read the range a chunk at a time; the text modes ask the
//! emulator to search its own disassembly (`Code.Search`, capability `code.search`), or disassemble the range here a
//! block at a time, skipping blocks that are all zero.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures::StreamExt;

use super::cdp::{Cdp, pb};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Text,
    Bytes,
    String,
    Regex,
    Refs,
}

impl Mode {
    /// The modes in Code Designer's order.
    pub const ALL: [Mode; 5] = [
        Mode::Text,
        Mode::Bytes,
        Mode::String,
        Mode::Regex,
        Mode::Refs,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Mode::Text => "text",
            Mode::Bytes => "bytes",
            Mode::String => "string",
            Mode::Regex => "regex",
            Mode::Refs => "refs",
        }
    }

    pub fn from_key(key: &str) -> Mode {
        Mode::ALL
            .into_iter()
            .find(|m| m.key() == key)
            .unwrap_or(Mode::Text)
    }

    pub fn label(self) -> &'static str {
        match self {
            Mode::Text => "Aa",
            Mode::Bytes => "0x",
            Mode::String => "\"ab\"",
            Mode::Regex => ".*",
            Mode::Refs => "ref",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Mode::Text => "Text in the listing",
            Mode::Bytes => "Byte pattern (?? matches any byte)",
            Mode::String => "String (ASCII/UTF-8, case-sensitive)",
            Mode::Regex => "Regular expression over the listing",
            Mode::Refs => "Instructions and pointers that refer to an address",
        }
    }

    pub fn placeholder(self) -> &'static str {
        match self {
            Mode::Text => "Search text",
            Mode::Bytes => "Byte pattern: 0x12 34 ?? CD",
            Mode::String => "String in memory",
            Mode::Regex => "Regular expression",
            Mode::Refs => "Target address (hex): 0x00100000",
        }
    }
}

/// A byte pattern: each byte, or None where any byte matches. None when the text is not one.
pub fn parse_byte_pattern(text: &str) -> Option<Vec<Option<u8>>> {
    let t = text.trim();
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    let cleaned = t
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if cleaned.is_empty() {
        return None;
    }
    // "12 34 AB" or "1234AB", with ?? wildcards in either.
    let tokens: Vec<String> = if cleaned.len() > 1 {
        cleaned
            .iter()
            .map(|s| {
                s.strip_prefix("0x")
                    .or_else(|| s.strip_prefix("0X"))
                    .unwrap_or(s)
                    .to_owned()
            })
            .collect()
    } else {
        let chars: Vec<char> = cleaned[0].chars().collect();
        chars.chunks(2).map(|c| c.iter().collect()).collect()
    };
    let mut bytes = Vec::with_capacity(tokens.len());
    for t in tokens {
        if t == "??" || t == "?" {
            bytes.push(None);
            continue;
        }
        if t.is_empty() || t.len() > 2 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        bytes.push(Some(u8::from_str_radix(&t, 16).ok()?));
    }
    bytes.iter().any(|b| b.is_some()).then_some(bytes)
}

/// Offsets in `data` where `pattern` matches, at most `limit`.
pub fn find_pattern(data: &[u8], pattern: &[Option<u8>], limit: usize) -> Vec<usize> {
    let mut found = Vec::new();
    if pattern.is_empty() || pattern.len() > data.len() {
        return found;
    }
    let Some(anchor) = pattern.iter().position(|b| b.is_some()) else {
        return found;
    };
    let first = pattern[anchor].unwrap_or(0);
    let end = data.len() - pattern.len();
    let mut from = anchor;
    while found.len() < limit {
        let Some(hit) = data[from..].iter().position(|&b| b == first) else {
            break;
        };
        let i = from + hit - anchor;
        if i > end {
            break;
        }
        if pattern
            .iter()
            .enumerate()
            .all(|(k, p)| p.is_none_or(|b| data[i + k] == b))
        {
            found.push(i);
        }
        from = from + hit + 1;
    }
    found
}

/// A string's UTF-8 bytes as a pattern.
pub fn string_pattern(text: &str) -> Option<Vec<Option<u8>>> {
    (!text.is_empty()).then(|| text.bytes().map(Some).collect())
}

/// How far after a `lui` its low half is looked for.
const LUI_REACH: usize = 8;

fn word(data: &[u8], at: usize, big_endian: bool) -> u32 {
    let b = [data[at], data[at + 1], data[at + 2], data[at + 3]];
    if big_endian {
        u32::from_be_bytes(b)
    } else {
        u32::from_le_bytes(b)
    }
}

/// Addresses (from `base`) of what refers to `target`: on every CPU, aligned words holding it (pointers); in MIPS code
/// also `j`/`jal` to it and a `lui` with an `addiu`/`ori`/load/store on the same register a few instructions later
/// that builds it; in x86 code also `call`/`jmp` rel32 to it.
pub fn find_refs(
    data: &[u8],
    base: u64,
    target: u64,
    isa: &str,
    big_endian: bool,
    limit: usize,
) -> Vec<u64> {
    let mut found = Vec::new();
    let t = target as u32;
    let mips = isa.starts_with("mips");
    let x86 = super::disassembly::variable_length(isa) && isa.contains("86");
    if x86 {
        // call rel32 (E8) and jmp rel32 (E9) land anywhere; check every byte.
        for at in 0..data.len().saturating_sub(4) {
            if found.len() >= limit {
                return found;
            }
            let op = data[at];
            if op != 0xe8 && op != 0xe9 {
                continue;
            }
            let rel = i32::from_le_bytes([data[at + 1], data[at + 2], data[at + 3], data[at + 4]]);
            let pc = base.wrapping_add(at as u64) as u32;
            if pc.wrapping_add(5).wrapping_add(rel as u32) == t {
                found.push(base + at as u64);
            }
        }
    }
    let hi = (t.wrapping_add(0x8000) >> 16) & 0xffff; // the lui half for a sign-extended low half
    let mut at = ((4 - (base & 3)) & 3) as usize;
    while at + 4 <= data.len() && found.len() < limit {
        let w = word(data, at, big_endian);
        let pc = base.wrapping_add(at as u64) as u32;
        let address = base + at as u64;
        let op = w >> 26;
        // A pointer, or a MIPS j/jal to the target.
        if (w == t && t != 0)
            || (mips
                && (op == 2 || op == 3)
                && ((pc.wrapping_add(4) & 0xf000_0000) | ((w & 0x03ff_ffff) << 2)) == t)
        {
            found.push(address);
        } else if mips && op == 0x0f {
            // lui rt, imm: look for the instruction completing the address.
            let rt = (w >> 16) & 0x1f;
            let upper = w & 0xffff;
            if upper == hi || upper == t >> 16 {
                for k in 1..=LUI_REACH {
                    if at + 4 * k + 4 > data.len() {
                        break;
                    }
                    let next = word(data, at + 4 * k, big_endian);
                    let nop = next >> 26;
                    if (next >> 21) & 0x1f != rt {
                        continue;
                    }
                    let imm = next & 0xffff;
                    let signed = (upper << 16).wrapping_add(imm as u16 as i16 as i32 as u32);
                    let ored = (upper << 16) | imm;
                    // addiu/daddiu, and loads and stores, add the sign-extended half; ori ors it.
                    let adds =
                        nop == 0x09 || nop == 0x19 || ((0x1e..=0x3f).contains(&nop) && nop != 0x2f);
                    if (adds && signed == t) || (nop == 0x0d && ored == t) {
                        found.push(address);
                        break;
                    }
                }
            }
        }
        at += 4;
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// A line as the text and regex searches see it where the emulator cannot search: address, label, instruction
/// ("mnemonic operands", one space apart, as Code.Search sees it) and comment.
pub fn line_text(address: u64, label: &str, instruction: &str, comment: &str) -> String {
    format!("{address:08x} {label} {instruction} {comment}")
}

/// How far past a label with no size the listing still names an address after it ("name+0x40").
pub const LABEL_REACH: u64 = 0x1000;

/// A label the text modes match by name.
#[derive(Clone, Debug)]
pub struct NamedLabel {
    pub address: u64,
    pub name: String,
    pub size: Option<u64>,
}

/// Where the stretch `labels[k]` names ends: the next label, its size or LABEL_REACH, whichever is first.
pub fn label_end(labels: &[NamedLabel], k: usize) -> u64 {
    let own = labels[k].address + labels[k].size.unwrap_or(LABEL_REACH);
    match labels.get(k + 1) {
        Some(next) => own.min(next.address),
        None => own,
    }
}

/// A matcher for the text modes.
pub enum Matcher {
    Text(String),
    Regex(regex::Regex),
}

impl Matcher {
    pub fn new(mode: Mode, query: &str) -> Result<Matcher, String> {
        match mode {
            Mode::Regex => regex::Regex::new(query)
                .map(Matcher::Regex)
                .map_err(|e| e.to_string()),
            _ => Ok(Matcher::Text(query.to_lowercase())),
        }
    }

    pub fn is_match(&self, line: &str) -> bool {
        match self {
            Matcher::Text(q) => line.to_lowercase().contains(q.as_str()),
            Matcher::Regex(re) => re.is_match(line),
        }
    }
}

/// How much of a bus with no regions a search covers.
const WINDOW: u64 = 16 << 20;

/// The range a search covers: the top-level region of the code space holding `address`, or the whole space when it
/// is memory. None where nothing searchable is.
pub fn search_range(
    d: &pb::TargetDescription,
    space: &str,
    address: u64,
) -> Option<(u64, u64, String)> {
    let space = d.spaces.iter().find(|s| s.id == space)?;
    if space.kind == pb::SpaceKind::Memory as i32 {
        return Some((space.base, space.size, space.name.clone()));
    }
    if space.regions.is_empty() {
        // A bus that names no regions (the Xbox's linear space): the 16 MiB around the address.
        let start = (address & !(WINDOW - 1)).max(space.base);
        let end = if space.size == 0 {
            start + WINDOW
        } else {
            (start + WINDOW).min(space.base + space.size)
        };
        return (end > start).then(|| {
            (
                start,
                end - start,
                format!("{} {start:08X}–{:08X}", space.name, end - 1),
            )
        });
    }
    let region = space
        .regions
        .iter()
        .find(|r| address >= r.start && address < r.start + r.length)?;
    // Memory a region mirrors, RAM and ROM are searchable; I/O blocks and devices are not.
    let searchable = region.mirror_of.is_some()
        || region.kind == pb::RegionKind::Ram as i32
        || region.kind == pb::RegionKind::Rom as i32;
    searchable.then(|| (region.start, region.length, region.name.clone()))
}

/// Where a search stands.
#[derive(Clone, Debug, Default)]
pub struct State {
    /// Match addresses, ascending.
    pub matches: Vec<u64>,
    /// 0..1 of the range searched.
    pub progress: f32,
    pub done: bool,
    pub error: Option<String>,
    /// Matches stopped at MAX_MATCHES.
    pub truncated: bool,
}

/// Bytes read per request.
const CHUNK: u64 = 1 << 20;
/// Requests in flight at once.
const PARALLEL: usize = 4;
/// Instructions disassembled per request.
const LINES: u64 = 4096;
/// Matches kept, at most.
pub const MAX_MATCHES: usize = 10_000;

/// What to search and how.
pub struct Request {
    pub cpu: String,
    pub isa: String,
    pub big_endian: bool,
    pub space: String,
    pub start: u64,
    pub length: u64,
    pub mode: Mode,
    pub query: String,
    /// Bytes per instruction, for the text modes' block size (4 on MIPS; a guess on variable-length code).
    pub instruction_size: u64,
    /// The space's labels by address, ascending, for the text modes.
    pub labels: Vec<NamedLabel>,
    /// The emulator searches its own disassembly (code.search).
    pub server_search: bool,
}

/// A running search: its state, shared with the task, and a flag that cancels it.
#[derive(Clone)]
pub struct Running {
    pub state: Arc<Mutex<State>>,
    pub cancelled: Arc<AtomicBool>,
}

impl Running {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> State {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// Checks the request and starts it on the CDP runtime. A request that cannot run is finished at once with its error.
pub fn start(cdp: Cdp, request: Request) -> Running {
    let running = Running {
        state: Arc::new(Mutex::new(State::default())),
        cancelled: Arc::new(AtomicBool::new(false)),
    };
    let fail = |e: &str| {
        let mut s = running.state.lock().expect("search state");
        *s = State {
            progress: 1.,
            done: true,
            error: Some(e.to_owned()),
            ..State::default()
        };
    };
    let query = request.query.trim().to_owned();
    let job = match request.mode {
        Mode::Bytes => match parse_byte_pattern(&query) {
            Some(p) => Job::Pattern(p),
            None => {
                fail("Not a byte pattern: hex bytes, ?? for any.");
                return running;
            }
        },
        Mode::String => match string_pattern(&request.query) {
            Some(p) => Job::Pattern(p),
            None => {
                fail("Type a string to find.");
                return running;
            }
        },
        Mode::Refs => {
            let t = query
                .strip_prefix("0x")
                .or_else(|| query.strip_prefix("0X"))
                .unwrap_or(&query);
            match (!t.is_empty() && t.len() <= 16)
                .then(|| u64::from_str_radix(t, 16).ok())
                .flatten()
            {
                Some(target) => Job::Refs(target),
                None => {
                    fail("Not an address: hex, like 0x00100000.");
                    return running;
                }
            }
        }
        Mode::Text | Mode::Regex => {
            if query.is_empty() {
                fail("Type something to find.");
                return running;
            }
            match Matcher::new(request.mode, &query) {
                Ok(m) => Job::Text(m),
                Err(e) => {
                    fail(&e);
                    return running;
                }
            }
        }
    };
    let task = running.clone();
    super::cdp::spawn(async move {
        let state = task.state.clone();
        let result = run(&cdp, &request, job, &task).await;
        let mut s = state.lock().expect("search state");
        if let Err(e) = result {
            s.error = Some(e);
            s.matches.clear();
        }
        s.progress = 1.;
        s.done = true;
    });
    running
}

enum Job {
    Pattern(Vec<Option<u8>>),
    Refs(u64),
    Text(Matcher),
}

fn set(running: &Running, f: impl FnOnce(&mut State)) {
    if let Ok(mut s) = running.state.lock() {
        f(&mut s);
    }
}

fn keep(found: &mut Vec<u64>) -> bool {
    let truncated = found.len() > MAX_MATCHES;
    found.truncate(MAX_MATCHES);
    truncated
}

async fn run(cdp: &Cdp, r: &Request, job: Job, running: &Running) -> Result<(), String> {
    match job {
        Job::Pattern(p) => {
            let data = read_range(cdp, r, running, 0.95).await?;
            let mut found: Vec<u64> = find_pattern(&data, &p, MAX_MATCHES + 1)
                .into_iter()
                .map(|o| r.start + o as u64)
                .collect();
            let truncated = keep(&mut found);
            set(running, |s| {
                s.matches = found;
                s.truncated = truncated;
            });
            Ok(())
        }
        Job::Refs(target) => {
            let data = read_range(cdp, r, running, 0.95).await?;
            let mut found = find_refs(
                &data,
                r.start,
                target,
                &r.isa,
                r.big_endian,
                MAX_MATCHES + 1,
            );
            let truncated = keep(&mut found);
            set(running, |s| {
                s.matches = found;
                s.truncated = truncated;
            });
            Ok(())
        }
        Job::Text(m) if r.server_search => served(cdp, r, &m, running).await,
        Job::Text(m) => text(cdp, r, &m, running).await,
    }
}

/// Reads the range into one buffer; unreadable bytes stay zero. Progress runs to `share` of the bar.
async fn read_range(
    cdp: &Cdp,
    r: &Request,
    running: &Running,
    share: f32,
) -> Result<Vec<u8>, String> {
    let mut data = vec![0u8; r.length as usize];
    let chunks: Vec<u64> = (0..r.length.div_ceil(CHUNK)).map(|i| i * CHUNK).collect();
    let total = chunks.len().max(1) as f32;
    let mut reads = futures::stream::iter(chunks.into_iter().map(|offset| {
        let cdp = cdp.clone();
        let space = r.space.clone();
        let size = CHUNK.min(r.length - offset);
        let address = r.start + offset;
        async move {
            let reply = cdp
                .memory_client()
                .read(pb::ReadMemoryRequest {
                    range: Some(pb::AddressRange {
                        space,
                        address,
                        length: size,
                    }),
                    peek: true,
                })
                .await
                .map(|r| r.into_inner());
            (offset, size, reply)
        }
    }))
    .buffer_unordered(PARALLEL);
    let mut read = 0.;
    while let Some((offset, size, reply)) = reads.next().await {
        if running.cancelled.load(Ordering::Relaxed) {
            return Err("Cancelled.".into());
        }
        let reply = reply.map_err(|s| super::cdp::describe(&s))?;
        let n = (size as usize).min(reply.data.len());
        let at = offset as usize;
        data[at..at + n].copy_from_slice(&reply.data[..n]);
        for u in reply.unreadable {
            let from = (at + u.offset as usize).min(data.len());
            let to = (from + u.length as usize).min(data.len());
            data[from..to].fill(0);
        }
        read += 1.;
        set(running, |s| s.progress = share * read / total);
    }
    Ok(data)
}

/// The emulator searches; labels whose names match add their stretches as targets.
async fn served(cdp: &Cdp, r: &Request, m: &Matcher, running: &Running) -> Result<(), String> {
    let named: Vec<(u64, u64)> = r
        .labels
        .iter()
        .enumerate()
        .filter(|(_, l)| m.is_match(&l.name))
        .map(|(k, l)| (l.address, label_end(&r.labels, k)))
        .collect();
    let reply = cdp
        .code_client()
        .search(pb::CodeSearchRequest {
            cpu: r.cpu.clone(),
            range: Some(pb::AddressRange {
                space: r.space.clone(),
                address: r.start,
                length: r.length,
            }),
            pattern: r.query.trim().to_owned(),
            regex: r.mode == Mode::Regex,
            targets: named
                .iter()
                .map(|&(a, end)| pb::AddressRange {
                    space: r.space.clone(),
                    address: a,
                    length: end - a,
                })
                .collect(),
            limit: MAX_MATCHES as u32,
        })
        .await
        .map_err(|s| super::cdp::describe(&s))?
        .into_inner();
    // The rows whose own label matches, with what the emulator found.
    let mut found: Vec<u64> = reply
        .addresses
        .into_iter()
        .chain(
            named
                .iter()
                .map(|&(a, _)| a)
                .filter(|&a| a >= r.start && a < r.start + r.length),
        )
        .collect();
    found.sort_unstable();
    found.dedup();
    let truncated = keep(&mut found) || reply.truncated;
    set(running, |s| {
        s.matches = found;
        s.truncated = truncated;
    });
    Ok(())
}

/// The range disassembled here, a block at a time, skipping blocks of zeros.
async fn text(cdp: &Cdp, r: &Request, m: &Matcher, running: &Running) -> Result<(), String> {
    let data = read_range(cdp, r, running, 0.1).await?;
    let size = r.instruction_size.max(1);
    let block = LINES * size;
    let blocks: Vec<u64> = (0..r.length.div_ceil(block))
        .map(|i| i * block)
        .filter(|&off| {
            let end = (off + block).min(r.length) as usize;
            data[off as usize..end].iter().any(|&b| b != 0)
        })
        .collect();
    let total = blocks.len().max(1) as f32;
    let label_at = |a: u64| -> &str {
        match r.labels.binary_search_by_key(&a, |l| l.address) {
            Ok(k) => &r.labels[k].name,
            Err(_) => "",
        }
    };
    let name_of = |a: u64| -> String {
        let k = r.labels.partition_point(|l| l.address <= a);
        if k == 0 {
            return String::new();
        }
        let l = &r.labels[k - 1];
        if a < label_end(&r.labels, k - 1) {
            match a - l.address {
                0 => l.name.clone(),
                o => format!("{}+0x{o:x}", l.name),
            }
        } else {
            String::new()
        }
    };
    let mut found = Vec::new();
    let mut searched = 0.;
    let mut truncated = false;
    let mut replies = futures::stream::iter(blocks.into_iter().map(|off| {
        let cdp = cdp.clone();
        let request = pb::DisassembleRequest {
            cpu: r.cpu.clone(),
            address: Some(pb::Address {
                space: r.space.clone(),
                address: r.start + off,
            }),
            count: LINES.min((r.length - off) / size).max(1) as u32,
            ..Default::default()
        };
        async move {
            cdp.code_client()
                .disassemble(request)
                .await
                .map(|r| r.into_inner())
        }
    }))
    .buffer_unordered(PARALLEL);
    while let Some(reply) = replies.next().await {
        if running.cancelled.load(Ordering::Relaxed) {
            return Err("Cancelled.".into());
        }
        let reply = reply.map_err(|s| super::cdp::describe(&s))?;
        for i in reply.instructions {
            let instruction = format!("{} {}", i.mnemonic, i.operands);
            let comment = i.target.map(name_of).unwrap_or_default();
            if m.is_match(&line_text(
                i.address,
                label_at(i.address),
                instruction.trim(),
                &comment,
            )) {
                found.push(i.address);
            }
        }
        searched += 1.;
        found.sort_unstable();
        truncated = found.len() > MAX_MATCHES;
        let shown: Vec<u64> = found.iter().copied().take(MAX_MATCHES).collect();
        set(running, |s| {
            s.matches = shown;
            s.progress = 0.1 + 0.9 * searched / total;
        });
        if truncated {
            break;
        }
    }
    found.truncate(MAX_MATCHES);
    set(running, |s| {
        s.matches = found;
        s.truncated = truncated;
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_byte_patterns() {
        assert_eq!(
            parse_byte_pattern("0x12 34 ?? CD"),
            Some(vec![Some(0x12), Some(0x34), None, Some(0xcd)])
        );
        assert_eq!(
            parse_byte_pattern("1234??"),
            Some(vec![Some(0x12), Some(0x34), None])
        );
        assert_eq!(
            parse_byte_pattern("12,0x34"),
            Some(vec![Some(0x12), Some(0x34)])
        );
        assert_eq!(parse_byte_pattern("?? ??"), None);
        assert_eq!(parse_byte_pattern("zz"), None);
        assert_eq!(parse_byte_pattern(""), None);
    }

    #[test]
    fn finds_patterns_with_wildcards() {
        let data = [0u8, 0x12, 0x34, 0x56, 0x12, 0x99, 0x56, 0x12];
        let p = parse_byte_pattern("12 ?? 56").unwrap();
        assert_eq!(find_pattern(&data, &p, usize::MAX), vec![1, 4]);
        assert_eq!(find_pattern(&data, &p, 1), vec![1]);
        let lead = parse_byte_pattern("?? 34").unwrap();
        assert_eq!(find_pattern(&data, &lead, usize::MAX), vec![1]);
        assert_eq!(
            find_pattern(b"xxabcab", &string_pattern("ab").unwrap(), 9),
            vec![2, 5]
        );
    }

    #[test]
    fn finds_mips_references() {
        // 0x1000: jal 0x00100040; 0x1004: lui v0, 0x0010; 0x1008: addiu v0, v0, 0x0040; 0x100c: .word 0x00100040
        let words: [u32; 4] = [0x0c04_0010, 0x3c02_0010, 0x2442_0040, 0x0010_0040];
        let data: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        assert_eq!(
            find_refs(&data, 0x1000, 0x0010_0040, "mips-r5900", false, 99),
            vec![0x1000, 0x1004, 0x100c]
        );
        // On ARM only the pointer counts.
        assert_eq!(
            find_refs(&data, 0x1000, 0x0010_0040, "arm-v5te", false, 99),
            vec![0x100c]
        );
    }

    #[test]
    fn finds_x86_calls_and_jumps() {
        // 0x80001000: call 0x80001010 (E8 0B 00 00 00); 0x80001005: jmp 0x80001010 (E9 06 00 00 00)
        let data = [0xe8, 0x0b, 0, 0, 0, 0xe9, 0x06, 0, 0, 0, 0x90, 0x90];
        assert_eq!(
            find_refs(&data, 0x8000_1000, 0x8000_1010, "x86", false, 99),
            vec![0x8000_1000, 0x8000_1005]
        );
    }

    #[test]
    fn matches_text_and_regular_expressions() {
        let line = line_text(0x100008, "main", "jal 0x0012a000", "sceCdRead");
        assert_eq!(line, "00100008 main jal 0x0012a000 sceCdRead");
        assert!(Matcher::new(Mode::Text, "SCECD").unwrap().is_match(&line));
        assert!(
            Matcher::new(Mode::Regex, r"^0010000\d main jal")
                .unwrap()
                .is_match(&line)
        );
        assert!(Matcher::new(Mode::Regex, "(").is_err());
    }

    #[test]
    fn searches_around_the_address_on_a_bus_with_no_regions() {
        let d = pb::TargetDescription {
            spaces: vec![pb::MemorySpace {
                id: "cpu".into(),
                name: "CPU (linear)".into(),
                kind: pb::SpaceKind::CpuBus as i32,
                size: 1 << 32,
                ..Default::default()
            }],
            ..Default::default()
        };
        let (start, length, name) = search_range(&d, "cpu", 0x8001_b02e).unwrap();
        assert_eq!((start, length), (0x8000_0000, 16 << 20));
        assert_eq!(name, "CPU (linear) 80000000–80FFFFFF");
    }

    #[test]
    fn label_stretches_end_at_the_next_label() {
        let labels = vec![
            NamedLabel {
                address: 0x100,
                name: "a".into(),
                size: None,
            },
            NamedLabel {
                address: 0x140,
                name: "b".into(),
                size: Some(8),
            },
            NamedLabel {
                address: 0x5000,
                name: "c".into(),
                size: None,
            },
        ];
        assert_eq!(label_end(&labels, 0), 0x140);
        assert_eq!(label_end(&labels, 1), 0x148);
        assert_eq!(label_end(&labels, 2), 0x5000 + LABEL_REACH);
    }
}
