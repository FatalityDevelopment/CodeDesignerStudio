//! Porting raw cheat codes from one game version to another (`web/src/contrib/cheats/cheatPorter.ts`), as Code
//! Designer's Cheat Porter: given an EE RAM dump of each version (the same moment in both: same level, same menu),
//! every address a code uses is found again in the target dump. The same four strategies are tried in order until
//! one is certain:
//!
//!   S1  the bytes just before the address (48, 32, 16), found in the target; copies the source also has elsewhere
//!       are dropped, the original position kept (most addresses do not move);
//!   S2  the game's own code: LUI + load/store/addiu pairs that make the address, fingerprinted with the address
//!       bytes masked, found in the target, and the address read back out of the matching instructions;
//!   S3  a longer anchor: the nearest meaningful bytes up to 512 before the address;
//!   S4  pointers: words in the source that point at the address (or a header just before it), read at the same
//!       place in the target.
//!
//! Code types are read as CodeBreaker / GameShark raw codes, so only words holding an address are changed (serial
//! writes, copies, pointer writes and multi-line conditionals keep their other lines).

use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub word1: u32,
    pub word2: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CheatBlock {
    pub name: String,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PortedLine {
    pub block: usize,
    pub line: usize,
    pub name: String,
    pub original: String,
    /// The ported code, when every address in it was found.
    pub ported: Option<String>,
    pub found: bool,
    pub method: String,
    /// 0..100.
    pub confidence: u32,
    pub ambiguous: bool,
    /// Other places it may be (the line with each), when ambiguous.
    pub candidates: Vec<String>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct PortResult {
    pub lines: Vec<PortedLine>,
    pub log: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct Resolved {
    found: bool,
    address: u32,
    method: String,
    confidence: u32,
    ambiguous: bool,
    candidates: Vec<u32>,
}

#[derive(Clone, Debug)]
struct Planned {
    index: usize,
    word1: u32,
    word2: u32,
    addr1: bool,
    addr2: bool,
    note: Option<String>,
}

const WINDOWS: [usize; 3] = [48, 32, 16];

fn hex(n: u32, digits: usize) -> String {
    format!("{n:0digits$X}")
}
fn addr_of(word: u32) -> u32 {
    word & 0x0fff_ffff
}
fn with_addr(word: u32, address: u32) -> u32 {
    (word & 0xf000_0000) | (address & 0x0fff_ffff)
}
fn format(w1: u32, w2: u32) -> String {
    format!("{} {}", hex(w1, 8), hex(w2, 8))
}

/// Raw code lists as blocks: a line that is not two hex words names the next block.
pub fn parse_cheat_blocks(text: &str) -> Vec<CheatBlock> {
    let mut blocks: Vec<CheatBlock> = Vec::new();
    let mut current: Option<usize> = None;
    for raw in text.lines() {
        let line = raw.trim();
        let line = line.strip_prefix('$').unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        let words: Vec<&str> = line
            .split(|c: char| c.is_whitespace() || c == ':')
            .filter(|w| !w.is_empty())
            .collect();
        let code = (words.len() == 2
            && words
                .iter()
                .all(|w| w.len() == 8 && w.chars().all(|c| c.is_ascii_hexdigit())))
        .then(|| {
            (
                u32::from_str_radix(words[0], 16).unwrap_or(0),
                u32::from_str_radix(words[1], 16).unwrap_or(0),
            )
        });
        if let Some((word1, word2)) = code {
            let i = match current {
                Some(i) => i,
                None => {
                    blocks.push(CheatBlock {
                        name: String::new(),
                        lines: Vec::new(),
                    });
                    blocks.len() - 1
                }
            };
            current = Some(i);
            blocks[i].lines.push(Line { word1, word2 });
            continue;
        }
        if ["//", "#", ";", "%"].iter().any(|p| line.starts_with(p)) {
            continue;
        }
        let name = line
            .trim_start_matches(['[', '+', '!'])
            .trim_start()
            .trim_end_matches([']', ':'])
            .trim_end()
            .to_owned();
        blocks.push(CheatBlock {
            name,
            lines: Vec::new(),
        });
        current = Some(blocks.len() - 1);
    }
    blocks.retain(|b| !b.lines.is_empty());
    blocks
}

/// Which words of each line hold an address, by code type; multi-line codes take their continuation lines.
fn plan(block: &CheatBlock) -> Vec<Planned> {
    let mut lines: Vec<Planned> = block
        .lines
        .iter()
        .enumerate()
        .map(|(index, l)| Planned {
            index,
            word1: l.word1,
            word2: l.word2,
            addr1: false,
            addr2: false,
            note: None,
        })
        .collect();
    let keep = |lines: &mut Vec<Planned>, from: usize, count: usize, note: &str| {
        for line in lines.iter_mut().skip(from).take(count) {
            line.note = Some(note.to_owned());
        }
    };
    let mut i = 0;
    while i < lines.len() {
        match lines[i].word1 >> 28 {
            0x3 => {
                lines[i].addr2 = true;
                lines[i].note = Some("Increment/decrement: address in the second word".into());
                if (lines[i].word1 >> 20) & 0xf >= 5 {
                    keep(&mut lines, i + 1, 1, "Increment/decrement amount");
                    i += 1;
                }
            }
            0x4 => {
                lines[i].addr1 = true;
                keep(
                    &mut lines,
                    i + 1,
                    1,
                    "Serial write step/increment: copied unchanged",
                );
                i += 1;
            }
            0x5 => {
                lines[i].addr1 = true;
                if i + 1 < lines.len() {
                    lines[i + 1].addr1 = true;
                    lines[i + 1].note = Some("Copy destination".into());
                }
                i += 1;
            }
            0x6 => {
                lines[i].addr1 = true;
                if i + 1 < lines.len() {
                    let levels = (lines[i + 1].word1 & 0xffff) as usize;
                    // Offset 1 sits in word 2 of the next line; the rest pack two per line.
                    let extra = 1 + levels / 2;
                    keep(
                        &mut lines,
                        i + 1,
                        extra,
                        "Pointer offsets: copied unchanged",
                    );
                    i += extra;
                }
            }
            0xb => lines[i].note = Some("Timer".into()),
            0xe => {
                lines[i].addr2 = true;
                lines[i].note = Some("Multi-line conditional: address in the second word".into());
            }
            0xf => {
                lines[i].addr1 = true;
                lines[i].addr2 = true;
                lines[i].note = Some("Master code: both words are code addresses".into());
            }
            _ => lines[i].addr1 = true,
        }
        i += 1;
    }
    lines
}

// ── Searching ────────────────────────────────────────────────────────────────

/// Every position of `needle` in `haystack`.
pub fn find_pattern(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let n = needle.len();
    if n == 0 || n > haystack.len() {
        return Vec::new();
    }
    // Scan for the needle's first non-zero byte, then compare.
    let pivot = needle.iter().position(|b| *b != 0).unwrap_or(0);
    let first = needle[pivot];
    let limit = haystack.len() - n;
    let mut out = Vec::new();
    let mut at = pivot;
    while at < haystack.len() {
        let Some(rel) = haystack[at..].iter().position(|b| *b == first) else {
            break;
        };
        let hit = at + rel;
        let start = hit - pivot;
        if start > limit {
            break;
        }
        if haystack[start..start + n] == *needle {
            out.push(start);
        }
        at = hit + 1;
    }
    out
}

/// Positions (every `step` bytes) where `pattern` matches except where `mask` is 0.
fn find_masked(haystack: &[u8], pattern: &[u8], mask: &[u8], step: usize) -> Vec<usize> {
    let Some(first) = mask.iter().position(|m| *m != 0) else {
        return Vec::new();
    };
    if pattern.len() > haystack.len() {
        return Vec::new();
    }
    let first_value = pattern[first];
    let limit = haystack.len() - pattern.len();
    (0..=limit)
        .step_by(step)
        .filter(|&i| {
            haystack[i + first] == first_value
                && pattern
                    .iter()
                    .zip(mask)
                    .enumerate()
                    .all(|(j, (p, m))| *m == 0 || haystack[i + j] == *p)
        })
        .collect()
}

fn by_distance(list: &mut [usize], origin: usize) {
    list.sort_by_key(|a| a.abs_diff(origin));
}

fn same(a: &[u8], at: usize, b: &[u8]) -> bool {
    at + b.len() <= a.len() && a[at..at + b.len()] == *b
}

fn word32(d: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
}

fn confidence_for(count: usize, floor: u32, step: u32) -> u32 {
    if count > 1 {
        100u32.saturating_sub((count as u32 - 1) * step).max(floor)
    } else {
        100
    }
}

fn resolve(source: &[u8], target: &[u8], address: u32, log: &mut Vec<String>) -> Resolved {
    let mut result = Resolved::default();
    let address_u = address as usize;
    if address_u >= source.len() {
        log.push(format!(
            "    Address is outside the {} MB source dump",
            source.len() >> 20
        ));
        result.method = "Address outside source dump".into();
        return result;
    }
    let take = |result: &mut Resolved,
                address: u32,
                method: String,
                confidence: u32,
                candidates: Vec<u32>| {
        if result.found && confidence <= result.confidence {
            return;
        }
        *result = Resolved {
            found: true,
            address,
            method,
            confidence,
            ambiguous: candidates.len() > 1,
            candidates: if candidates.len() > 1 {
                candidates.into_iter().take(8).collect()
            } else {
                Vec::new()
            },
        };
    };

    // S1: the bytes before the address.
    for window in WINDOWS {
        if address_u < window {
            log.push(format!(
                "    [S1 {window}B window] Address out of range: skipping"
            ));
            continue;
        }
        let start = address_u - window;
        let pattern = &source[start..address_u];
        if pattern.iter().all(|b| *b == 0) {
            log.push(format!(
                "    [S1 {window}B window] All-zero pattern: skipping"
            ));
            continue;
        }
        let matches = find_pattern(target, pattern);
        if matches.is_empty() {
            log.push(format!("    [S1] HexPattern-{window}: no match"));
            continue;
        }
        let mut useful: Vec<usize> = matches
            .iter()
            .copied()
            .filter(|&m| m == start || !same(source, m, pattern))
            .collect();
        if useful.is_empty() {
            log.push(format!(
                "    [S1] HexPattern-{window}: only copies present in both dumps: skipping"
            ));
            continue;
        }
        by_distance(&mut useful, start);
        let confidence = confidence_for(useful.len(), 20, 25);
        let filtered = if useful.len() < matches.len() {
            "-filtered"
        } else {
            ""
        };
        log.push(if useful.len() > 1 {
            format!(
                "    [S1] HexPattern-{window}: {} candidates, best 0x{}",
                useful.len(),
                hex((useful[0] + window) as u32, 6)
            )
        } else {
            format!(
                "    [S1] HexPattern-{window}: unique match → 0x{} ✓",
                hex((useful[0] + window) as u32, 6)
            )
        });
        take(
            &mut result,
            (useful[0] + window) as u32,
            format!("HexPattern-{window}{filtered}"),
            confidence,
            useful.iter().map(|m| (m + window) as u32).collect(),
        );
        break;
    }

    // S2: the code that makes the address.
    if !result.found || result.confidence < 100 {
        let refs = code_references(source, address, log);
        if refs.is_empty() {
            log.push("    [S2] No direct MIPS code references found".into());
        }
        for (lui, use_) in refs {
            let before = lui.min(32);
            let after = (source.len() - use_).min(16);
            let start = lui - before;
            let length = use_ + after - start;
            if length == 0 || start + length > source.len() {
                continue;
            }
            let fingerprint = &source[start..start + length];
            let mut mask = vec![0xffu8; length];
            let use_at = use_ - start;
            let lui_at = lui - start;
            for k in [use_at, use_at + 1, lui_at, lui_at + 1] {
                mask[k] = 0;
            }
            let matches = find_masked(target, fingerprint, &mask, 4);
            if matches.is_empty() {
                log.push(format!("    [S2] Fingerprint-{length}B: no match"));
                continue;
            }
            let mut candidates: Vec<usize> = Vec::new();
            for m in matches {
                let low =
                    u16::from_le_bytes([target[m + use_at], target[m + use_at + 1]]) as i16 as i32;
                let high = u16::from_le_bytes([target[m + lui_at], target[m + lui_at + 1]]) as u32;
                let next = ((high << 16).wrapping_add(low as u32) & 0x1fff_ffff) as usize;
                if next > 0 && next < target.len() && !candidates.contains(&next) {
                    candidates.push(next);
                }
            }
            if candidates.is_empty() {
                continue;
            }
            by_distance(&mut candidates, address_u);
            let confidence = confidence_for(candidates.len(), 40, 30);
            log.push(if candidates.len() > 1 {
                format!(
                    "    [S2] Fingerprint-{length}B: {} candidates, best 0x{}",
                    candidates.len(),
                    hex(candidates[0] as u32, 6)
                )
            } else {
                format!(
                    "    [S2] Fingerprint-{length}B: unique match → 0x{} ✓",
                    hex(candidates[0] as u32, 6)
                )
            });
            take(
                &mut result,
                candidates[0] as u32,
                format!("CodeRef-{length}B"),
                confidence,
                candidates.iter().map(|c| *c as u32).collect(),
            );
            if result.confidence == 100 {
                break;
            }
        }
    }

    // S3: a longer anchor before it.
    if !result.found || result.confidence < 100 {
        let mut back = 8;
        while back <= 512 && back <= address_u {
            let start = address_u - back;
            let pattern = &source[start..address_u];
            if pattern.iter().filter(|b| **b != 0).count() >= 4 {
                let raw = find_pattern(target, pattern);
                let mut dynamic: Vec<usize> = raw
                    .into_iter()
                    .filter(|&m| m == start || !same(source, m, pattern))
                    .collect();
                if !dynamic.is_empty() {
                    by_distance(&mut dynamic, start);
                    let confidence = confidence_for(dynamic.len(), 20, 25);
                    log.push(format!(
                        "    [S3] AnchorSearch-{back}B: {} dynamic candidate(s)",
                        dynamic.len()
                    ));
                    take(
                        &mut result,
                        (dynamic[0] + back) as u32,
                        format!("AnchorSearch-{back}B"),
                        confidence,
                        dynamic.iter().map(|m| (m + back) as u32).collect(),
                    );
                    break;
                }
            }
            back += 4;
        }
    }

    // S4: pointers to it.
    if !result.found || result.confidence < 100 {
        let mut refs: Vec<(u32, u32)> = vec![(address, 0)];
        let mut back = 4;
        while back <= 64 && refs.len() < 4 {
            if address_u < back || address_u - back + 4 > source.len() {
                break;
            }
            let at = address_u - back;
            if word32(source, at) != 0 {
                refs.push((at as u32, back as u32));
            }
            back += 4;
        }
        let mut seen = HashSet::new();
        let mut candidates: Vec<(u32, u32, String)> = Vec::new();
        for (value, header) in refs {
            let places = find_pattern(source, &value.to_le_bytes());
            if places.is_empty() || places.len() > 32 {
                continue;
            }
            log.push(format!(
                "    [S4] Found {} pointer(s) to 0x{value:X} (hdrOffset={header})",
                places.len()
            ));
            for at in &places {
                if at + 4 > target.len() {
                    continue;
                }
                let pointer = word32(target, *at);
                if pointer == 0 {
                    continue;
                }
                let next = pointer.wrapping_add(header);
                if next == 0 || next as usize >= target.len() || !seen.insert(next) {
                    continue;
                }
                let confidence = if places.len() == 1 {
                    100
                } else {
                    100u32
                        .saturating_sub((places.len() as u32 - 1) * 10)
                        .max(30)
                };
                candidates.push((next, confidence, format!("PtrScan-hdr{header}")));
            }
        }
        candidates.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then(a.0.abs_diff(address).cmp(&b.0.abs_diff(address)))
        });
        if let Some((first, confidence, method)) = candidates.first().cloned() {
            take(
                &mut result,
                first,
                method,
                confidence,
                candidates.iter().map(|c| c.0).collect(),
            );
        } else {
            log.push("    [S4] No pointer match found".into());
        }
    }

    if !result.found {
        result.method = "No match: all strategies exhausted".into();
    }
    result
}

/// LUI + load/store/addiu pairs in the source that make `address` (user, KSEG0, KSEG1): (LUI offset, use offset).
fn code_references(source: &[u8], address: u32, log: &mut Vec<String>) -> Vec<(usize, usize)> {
    let mut refs = Vec::new();
    for base in [0u32, 0x8000_0000, 0xa000_0000] {
        let v = base.wrapping_add(address);
        let low = v & 0xffff;
        // Assemblers add one to LUI when the low half is negative.
        let lui = (((v >> 16) & 0xffff) + u32::from(low >= 0x8000)) & 0xffff;
        let mut i = 0;
        while i + 4 <= source.len() && refs.len() < 8 {
            if source[i] == (lui & 0xff) as u8
                && source[i + 1] == (lui >> 8) as u8
                && source[i + 3] == 0x3c
            {
                let limit = (source.len() - 4).min(i + 256);
                let mut j = i + 4;
                while j <= limit {
                    if source[j] == (low & 0xff) as u8 && source[j + 1] == (low >> 8) as u8 {
                        let op = source[j + 3] >> 2;
                        if (0x08..=0x0f).contains(&op) || (0x20..=0x2f).contains(&op) {
                            refs.push((i, j));
                            log.push(format!(
                                "    [S2]   Found: LUI@0x{i:X} + ref@0x{j:X} (vbase=0x{})",
                                hex(base, 8)
                            ));
                        }
                        break;
                    }
                    j += 4;
                }
            }
            i += 4;
        }
        if refs.len() >= 8 {
            break;
        }
    }
    refs
}

/// Ports `blocks` from the `source` dump's addresses to the `target` dump's; `progress` hears each address done.
pub fn port_cheats(
    source: &[u8],
    target: &[u8],
    blocks: &[CheatBlock],
    mut progress: impl FnMut(usize, usize),
) -> PortResult {
    let mut log = Vec::new();
    let plans: Vec<Vec<Planned>> = blocks.iter().map(plan).collect();
    let mut unique: Vec<u32> = Vec::new();
    for l in plans.iter().flatten() {
        for (on, word) in [(l.addr1, l.word1), (l.addr2, l.word2)] {
            if on && !unique.contains(&addr_of(word)) {
                unique.push(addr_of(word));
            }
        }
    }
    let total: usize = blocks.iter().map(|b| b.lines.len()).sum();
    let s = |n: usize, one: &str, many: &str| {
        if n == 1 {
            one.to_owned()
        } else {
            many.to_owned()
        }
    };
    log.push(format!(
        "{total} code line{} in {} block{}, {} unique address{} to resolve.",
        s(total, "", "s"),
        blocks.len(),
        s(blocks.len(), "", "s"),
        unique.len(),
        s(unique.len(), "", "es"),
    ));
    log.push(String::new());
    let mut cache: HashMap<u32, Resolved> = HashMap::new();
    for (done, address) in unique.iter().enumerate() {
        log.push(format!("Resolving 0x{}…", hex(*address, 6)));
        let r = resolve(source, target, *address, &mut log);
        cache.insert(*address, r);
        log.push(String::new());
        progress(done + 1, unique.len());
    }
    let mut lines = Vec::new();
    for (b, block) in blocks.iter().enumerate() {
        log.push(format!(
            "--- {} ---",
            if block.name.is_empty() {
                "(unnamed)"
            } else {
                &block.name
            }
        ));
        for line in &plans[b] {
            let original = format(line.word1, line.word2);
            let base = PortedLine {
                block: b,
                line: line.index,
                name: block.name.clone(),
                original: original.clone(),
                found: true,
                method: "Unchanged".into(),
                confidence: 100,
                note: line.note.clone(),
                ..Default::default()
            };
            if !line.addr1 && !line.addr2 {
                log.push(format!(
                    "  {original} → unchanged ({})",
                    line.note.clone().unwrap_or_default()
                ));
                lines.push(PortedLine {
                    ported: Some(original),
                    ..base
                });
                continue;
            }
            let first = line.addr1.then(|| cache[&addr_of(line.word1)].clone());
            let second = line.addr2.then(|| cache[&addr_of(line.word2)].clone());
            let primary = first.clone().or(second.clone()).expect("one address");
            let mut out = PortedLine {
                found: first.as_ref().is_none_or(|f| f.found)
                    && second.as_ref().is_none_or(|f| f.found),
                method: match (&first, &second) {
                    (Some(a), Some(b)) => format!("{} + {}", a.method, b.method),
                    _ => primary.method.clone(),
                },
                confidence: first
                    .as_ref()
                    .map_or(100, |f| f.confidence)
                    .min(second.as_ref().map_or(100, |f| f.confidence)),
                ambiguous: first.as_ref().is_some_and(|f| f.ambiguous)
                    || second.as_ref().is_some_and(|f| f.ambiguous),
                ..base
            };
            if out.found {
                let w1 = first
                    .as_ref()
                    .map_or(line.word1, |f| with_addr(line.word1, f.address));
                let w2 = second
                    .as_ref()
                    .map_or(line.word2, |f| with_addr(line.word2, f.address));
                out.ported = Some(format(w1, w2));
                if primary.ambiguous {
                    out.candidates = primary
                        .candidates
                        .iter()
                        .map(|a| {
                            if first.is_some() {
                                format(with_addr(line.word1, *a), w2)
                            } else {
                                format(w1, with_addr(line.word2, *a))
                            }
                        })
                        .collect();
                }
                log.push(format!(
                    "  {original} → {}  (confidence {}%, method: {})",
                    out.ported.as_deref().unwrap_or_default(),
                    out.confidence,
                    out.method
                ));
            } else {
                log.push(format!("  {original} → NOT FOUND"));
            }
            lines.push(out);
        }
        log.push(String::new());
    }
    log.push(format!(
        "Complete: {}/{} codes ported.",
        lines.iter().filter(|l| l.found).count(),
        lines.len()
    ));
    PortResult { lines, log }
}

/// The ported list as text: each block's name, then its codes (unported ones kept, marked).
pub fn ported_text(blocks: &[CheatBlock], lines: &[PortedLine]) -> String {
    blocks
        .iter()
        .enumerate()
        .map(|(b, block)| {
            let mut out: Vec<String> = Vec::new();
            if !block.name.is_empty() {
                out.push(block.name.clone());
            }
            out.extend(
                lines
                    .iter()
                    .filter(|l| l.block == b)
                    .map(|l| match &l.ported {
                        Some(p) if l.found => p.clone(),
                        _ => format!("{}  // not found", l.original),
                    }),
            );
            out.join("\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: usize = 1 << 20;

    /// Pseudo-random bytes, the same for a seed.
    fn noise(length: usize, seed: u32) -> Vec<u8> {
        let mut x = if seed == 0 { 1 } else { seed };
        (0..length)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x & 0xff) as u8
            })
            .collect()
    }

    /// A source dump and a target where everything from `from` on moved up by `shift`.
    fn dumps(from: usize, shift: usize) -> (Vec<u8>, Vec<u8>) {
        let source = noise(SIZE, 7);
        let mut target = Vec::with_capacity(SIZE);
        target.extend_from_slice(&source[..from]);
        target.extend_from_slice(&noise(shift, 99));
        target.extend_from_slice(&source[from..SIZE - shift]);
        (source, target)
    }

    #[test]
    fn finds_patterns_as_index_of_would() {
        let hay = [1, 2, 3, 0, 1, 2, 3, 1, 2];
        assert_eq!(find_pattern(&hay, &[1, 2, 3]), [0, 4]);
        assert_eq!(find_pattern(&hay, &[0, 1]), [3]);
        assert!(find_pattern(&hay, &[9]).is_empty());
    }

    #[test]
    fn reads_code_lists_as_named_blocks() {
        let blocks = parse_cheat_blocks(
            "Infinite Health\n20100040 00000063\n$20100044 00000001\n\n// note\nMoney\n10100100 0000FFFF\n",
        );
        let names: Vec<(&str, usize)> = blocks
            .iter()
            .map(|b| (b.name.as_str(), b.lines.len()))
            .collect();
        assert_eq!(names, [("Infinite Health", 2), ("Money", 1)]);
        assert_eq!(
            blocks[0].lines[0],
            Line {
                word1: 0x2010_0040,
                word2: 0x63
            }
        );
    }

    #[test]
    fn moves_addresses_to_where_their_surroundings_went() {
        let (source, target) = dumps(0x8_0000, 0x40);
        let blocks = parse_cheat_blocks("Health\n20090040 00000063\n\nEarly\n10001000 0000FFFF\n");
        let r = port_cheats(&source, &target, &blocks, |_, _| {});
        let got: Vec<(String, Option<String>, u32)> = r
            .lines
            .iter()
            .map(|l| (l.original.clone(), l.ported.clone(), l.confidence))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "20090040 00000063".into(),
                    Some("20090080 00000063".into()),
                    100
                ),
                (
                    "10001000 0000FFFF".into(),
                    Some("10001000 0000FFFF".into()),
                    100
                ),
            ]
        );
        assert!(r.lines[0].method.contains("HexPattern"));
        assert_eq!(r.log.last().unwrap(), "Complete: 2/2 codes ported.");
        assert_eq!(
            ported_text(&blocks, &r.lines),
            "Health\n20090080 00000063\n\nEarly\n10001000 0000FFFF"
        );
    }

    #[test]
    fn ports_only_the_address_words_of_multi_line_codes() {
        let (source, target) = dumps(0x8_0000, 0x40);
        let blocks = parse_cheat_blocks(
            "Copy\n50090040 00000010\n00090100 00000000\nTimer\nB0001000 00000000\n",
        );
        let r = port_cheats(&source, &target, &blocks, |_, _| {});
        let ported: Vec<String> = r
            .lines
            .iter()
            .map(|l| l.ported.clone().unwrap_or_default())
            .collect();
        assert_eq!(
            ported,
            [
                "50090080 00000010",
                "00090140 00000000",
                "B0001000 00000000"
            ]
        );
        assert_eq!(r.lines[2].method, "Unchanged");
    }

    #[test]
    fn says_when_an_address_cannot_be_found() {
        let source = noise(SIZE, 3);
        let target = noise(SIZE, 4);
        let r = port_cheats(
            &source,
            &target,
            &parse_cheat_blocks("X\n20090040 00000001"),
            |_, _| {},
        );
        assert!(!r.lines[0].found);
        assert!(r.lines[0].ported.is_none());
    }
}
