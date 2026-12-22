//! What the Memory editor does to memory: reading and writing ranges of a space (the emulator's, or a memory dump's
//! file), the edits made for Undo and Redo, hex text as bytes, and searching for bytes with wildcards.

use std::sync::Arc;

use gpui_kit::{App, AsyncApp};

use super::{
    cdp::{self, Cdp, pb},
    memory_dump::{self, Dump},
    target,
};

/// The most one copy, paste or fill takes.
pub const MOST: u64 = 1 << 20;
/// Bytes a search reads at a time.
const CHUNK: u64 = 1 << 20;
/// Edits kept for Undo, in bytes.
const KEPT: usize = 32 << 20;

/// Where a space's memory is.
#[derive(Clone)]
pub enum Source {
    Dump(Dump),
    Target(Cdp),
}

impl Source {
    pub fn of(space: &str, cx: &App) -> Option<Self> {
        match memory_dump::get(cx, space) {
            Some(d) => Some(Self::Dump(d)),
            None => target::connection(cx).map(Self::Target),
        }
    }

    pub async fn read(
        &self,
        space: &str,
        address: u64,
        length: u64,
        cx: &AsyncApp,
    ) -> Result<pb::ReadMemoryReply, String> {
        match self.clone() {
            Self::Dump(d) => Ok(cx
                .background_executor()
                .spawn(async move { memory_dump::read(&d, address, length) })
                .await),
            Self::Target(cdp) => {
                let request = pb::ReadMemoryRequest {
                    range: Some(pb::AddressRange {
                        space: space.to_owned(),
                        address,
                        length,
                    }),
                    peek: true,
                };
                cdp::run(async move { cdp.memory_client().read(request).await })
                    .await?
                    .map(tonic::Response::into_inner)
                    .map_err(|e| cdp::describe(&e))
            }
        }
    }

    pub async fn write(
        &self,
        space: &str,
        address: u64,
        data: Vec<u8>,
        cx: &AsyncApp,
    ) -> Result<(), String> {
        match self.clone() {
            Self::Dump(d) => {
                cx.background_executor()
                    .spawn(async move { memory_dump::write(&d, address, &data) })
                    .await
            }
            Self::Target(cdp) => {
                let request = pb::WriteMemoryRequest {
                    address: Some(pb::Address {
                        space: space.to_owned(),
                        address,
                    }),
                    data,
                };
                cdp::run(async move { cdp.memory_client().write(request).await })
                    .await?
                    .map(|_| ())
                    .map_err(|e| cdp::describe(&e))
            }
        }
    }
}

// ── Undo ────────────────────────────────────────────────────────────────────

/// Bytes that were replaced. `run` tells the emulators apart: another one's memory is not put back.
#[derive(Clone, Debug, PartialEq)]
pub struct Edit {
    pub space: String,
    pub address: u64,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    pub run: u64,
}

#[derive(Default)]
pub struct History {
    undo: Vec<Edit>,
    redo: Vec<Edit>,
}

impl History {
    /// `continues`: the second digit of the byte the edit before changed, undone with it.
    pub fn add(&mut self, edit: Edit, continues: bool) {
        self.redo.clear();
        if continues
            && let Some(last) = self.undo.last_mut()
            && (&last.space, last.address, last.after.len(), last.run)
                == (&edit.space, edit.address, 1, edit.run)
        {
            last.after = edit.after;
            return;
        }
        self.undo.push(edit);
        let mut kept: usize = self.undo.iter().map(|e| e.after.len()).sum();
        while kept > KEPT {
            kept -= self.undo.remove(0).after.len();
        }
    }

    /// The edit to undo (or redo) next. Those of an emulator that is gone are dropped.
    pub fn take(&mut self, undo: bool, run_of: impl Fn(&str) -> u64) -> Option<Edit> {
        let list = if undo { &mut self.undo } else { &mut self.redo };
        while let Some(edit) = list.pop() {
            if edit.run == run_of(&edit.space) {
                return Some(edit);
            }
        }
        None
    }

    /// An edit taken was undone (or redone); when that failed it stays where it was.
    pub fn done(&mut self, edit: Edit, undo: bool, worked: bool) {
        if undo == worked {
            self.redo.push(edit);
        } else {
            self.undo.push(edit);
        }
    }
}

// ── Bytes as text ───────────────────────────────────────────────────────────

/// Bytes as the editor copies them: "12 34 AB", 16 to a line.
pub fn to_hex(bytes: &[u8]) -> String {
    bytes
        .chunks(16)
        .map(|row| {
            row.iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

/// Bytes to look for; None is any byte.
pub type Pattern = Arc<[Option<u8>]>;

/// Hex digits with any spacing, `??` for any byte. None when it is something else.
fn hex_pattern(text: &str) -> Option<Vec<Option<u8>>> {
    let mut digits = String::new();
    for word in text.split(|c: char| c.is_whitespace() || c == ',') {
        digits.push_str(
            word.strip_prefix("0x")
                .or_else(|| word.strip_prefix("0X"))
                .unwrap_or(word),
        );
    }
    if digits.is_empty() || !digits.is_ascii() || !digits.len().is_multiple_of(2) {
        return None;
    }
    (0..digits.len())
        .step_by(2)
        .map(|i| match &digits[i..i + 2] {
            "??" => Some(None),
            // from_str_radix would take a sign.
            d if d.bytes().all(|b| b.is_ascii_hexdigit()) => {
                u8::from_str_radix(d, 16).ok().map(Some)
            }
            _ => None,
        })
        .collect()
}

/// Hex text as bytes ("12 34", "1234", "0x12, 0x34").
pub fn from_hex(text: &str) -> Option<Vec<u8>> {
    hex_pattern(text)?.into_iter().collect()
}

/// What Find looks for: bytes in hex, or text (in quotes, or anything that is not hex).
pub fn pattern(text: &str) -> Option<Pattern> {
    let text = text.trim();
    let quoted = text
        .strip_prefix('"')
        .map(|t| t.strip_suffix('"').unwrap_or(t));
    let found = match quoted {
        Some(t) => t.bytes().map(Some).collect(),
        None => hex_pattern(text).unwrap_or_else(|| text.bytes().map(Some).collect()),
    };
    found.iter().any(Option::is_some).then(|| found.into())
}

fn position(data: &[u8], pattern: &[Option<u8>]) -> Option<usize> {
    data.windows(pattern.len()).position(|w| {
        w.iter()
            .zip(pattern)
            .all(|(b, p)| p.is_none_or(|p| p == *b))
    })
}

// ── Find ────────────────────────────────────────────────────────────────────

/// The memory of a space worth searching: its RAM and ROM where it says so (a virtual space of 4 GiB is mostly
/// nothing), else all of it. A CPU's address space shows memory kept in other spaces as mirrors, often many times:
/// the first of each counts. In order, as (start, end).
pub fn searched(space: &pb::MemorySpace) -> Vec<(u64, u64)> {
    let mut regions: Vec<&pb::Region> = space.regions.iter().collect();
    regions.sort_by_key(|r| r.start);
    let mut shown = Vec::new();
    let mut parts: Vec<(u64, u64)> = regions
        .into_iter()
        .filter(|r| match pb::RegionKind::try_from(r.kind) {
            Ok(pb::RegionKind::Ram | pb::RegionKind::Rom | pb::RegionKind::Mirror) => {
                match &r.mirror_of {
                    Some(of) if of.space == space.id || shown.contains(&of) => false,
                    Some(of) => {
                        shown.push(of);
                        true
                    }
                    None => r.kind != pb::RegionKind::Mirror as i32,
                }
            }
            _ => false,
        })
        .map(|r| (r.start, (r.start + r.length).min(space.size)))
        .filter(|(start, end)| start < end)
        .collect();
    if parts.is_empty() {
        parts.push((0, space.size));
    }
    parts.sort();
    parts
}

/// The parts from `from` on, then those before it: a search that wraps round.
fn from_there(parts: &[(u64, u64)], from: u64) -> Vec<(u64, u64)> {
    let after = parts
        .iter()
        .filter(|(_, end)| *end > from)
        .map(|(start, end)| (*start.max(&from), *end));
    let before = parts
        .iter()
        .filter(|(start, _)| *start < from)
        .map(|(start, end)| (*start, *end));
    after.chain(before).collect()
}

/// The next place `pattern` is at, from `from` on and round to it again.
pub async fn find(
    source: Source,
    space: String,
    parts: Vec<(u64, u64)>,
    from: u64,
    pattern: Pattern,
    cx: &AsyncApp,
) -> Result<Option<u64>, String> {
    let overlap = pattern.len() as u64 - 1;
    for (start, end) in from_there(&parts, from) {
        let mut at = start;
        while at < end {
            let length = (CHUNK + overlap).min(end - at);
            let reply = source.read(&space, at, length, cx).await?;
            let p = pattern.clone();
            let found = cx
                .background_executor()
                .spawn(async move { position(&reply.data, &p) })
                .await;
            if let Some(offset) = found {
                return Ok(Some(at + offset as u64));
            }
            at += CHUNK;
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(address: u64, before: u8, after: u8) -> Edit {
        Edit {
            space: "ram".into(),
            address,
            before: vec![before],
            after: vec![after],
            run: 1,
        }
    }

    #[test]
    fn reads_hex_as_people_write_it() {
        for text in ["12 34 ab", "1234AB", "0x12, 0x34, 0xAB", "12\r\n34\tab"] {
            assert_eq!(from_hex(text), Some(vec![0x12, 0x34, 0xab]), "{text}");
        }
        for text in ["", "123", "hello", "12 ??", "+1 -2", "é1"] {
            assert_eq!(from_hex(text), None, "{text}");
        }
        let bytes: Vec<u8> = (0..20).collect();
        assert_eq!(from_hex(&to_hex(&bytes)), Some(bytes));
    }

    #[test]
    fn finds_bytes_with_wildcards_and_text() {
        let data = b"\x01\x02\x03 Player \x01\x09\x03";
        let find = |t: &str| position(data, &pattern(t).unwrap());
        assert_eq!(find("01 02 03"), Some(0));
        assert_eq!(find("01 ?? 03"), Some(0));
        assert_eq!(find("09 ??"), Some(12));
        assert_eq!(find("Player"), Some(4));
        assert_eq!(find("\"Pl"), Some(4));
        assert_eq!(find("\"02\""), None);
        assert_eq!(find("Players"), None);
        assert!(pattern("?? ??").is_none() && pattern(" ").is_none());
    }

    #[test]
    fn a_search_goes_round_the_parts_worth_searching() {
        let region = |kind: pb::RegionKind, start, length| pb::Region {
            kind: kind as i32,
            start,
            length,
            ..Default::default()
        };
        let mut space = pb::MemorySpace {
            size: 1 << 32,
            regions: vec![
                region(pb::RegionKind::Rom, 0x1000, 0x100),
                region(pb::RegionKind::Ram, 0, 0x100),
                region(pb::RegionKind::Io, 0x500, 0x100),
                region(pb::RegionKind::Mirror, 0x2000, 0x100),
            ],
            ..Default::default()
        };
        let parts = searched(&space);
        assert_eq!(parts, [(0, 0x100), (0x1000, 0x1100)]);
        assert_eq!(
            from_there(&parts, 0x80),
            [(0x80, 0x100), (0x1000, 0x1100), (0, 0x100)]
        );
        // The PS2's EE sees its RAM, kept in a space of its own, at several addresses.
        let ram = |start, space: &str| pb::Region {
            mirror_of: Some(pb::Address {
                space: space.into(),
                address: 0,
            }),
            ..region(pb::RegionKind::Mirror, start, 0x100)
        };
        space.id = "ee".into();
        space.regions = vec![
            ram(0x8000, "ee-ram"),
            ram(0, "ee-ram"),
            ram(0x4000, "bios"),
            ram(0x6000, "ee"),
        ];
        assert_eq!(searched(&space), [(0, 0x100), (0x4000, 0x4100)]);
        space.regions.clear();
        assert_eq!(searched(&space), [(0, 1 << 32)]);
    }

    #[test]
    fn undo_and_redo_go_back_and_forth() {
        let mut h = History::default();
        let run = |_: &str| 1;
        h.add(edit(0, 0xaa, 0x1a), false);
        // The byte's second digit is part of the same change.
        h.add(edit(0, 0x1a, 0x12), true);
        h.add(edit(1, 0, 5), false);
        let last = h.take(true, run).unwrap();
        assert_eq!(last, edit(1, 0, 5));
        // It could not be written: still there to undo.
        h.done(last, true, false);
        let last = h.take(true, run).unwrap();
        h.done(last, true, true);
        let first = h.take(true, run).unwrap();
        assert_eq!(first, edit(0, 0xaa, 0x12));
        h.done(first, true, true);
        assert_eq!(h.take(true, run), None);
        let again = h.take(false, run).unwrap();
        assert_eq!(again.address, 0);
        h.done(again, false, true);
        // Another emulator runs now.
        assert_eq!(h.take(true, |_| 2), None);
    }
}
