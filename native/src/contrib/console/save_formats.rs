//! PS2 save files of the tools that copy saves off a memory card, read into one save that a card takes: .psu (EMS,
//! uLaunchELF; memory_card.rs), .max (Action Replay Max: LZARI-compressed), .cbs (CodeBreaker: RC4, then zlib), .sps
//! and .xps (SharkPort, X-Port) and .psv (the PS3's exports of PS2 saves). A file is told by its first bytes, whatever
//! it is called. The PS2 pack's `saveFormats.ts`, whose layouts follow mymc+.

use super::memory_card::{self as card, Entry, NAME, Save, SaveFile, Time};

/// The extensions Import reads.
pub const EXTENSIONS: &str = ".psu, .max, .cbs, .sps, .xps, .psv";
const DIR: u32 = 0x0020;
const FILE: u32 = 0x0010;
/// More than a card holds: a size above it is not one.
const TOO_MUCH: usize = 64 << 20;

fn u16_at(b: &[u8], o: usize) -> usize {
    usize::from(u16::from_le_bytes([b[o], b[o + 1]]))
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// A name up to its zero.
fn name(b: &[u8]) -> String {
    b.iter()
        .take_while(|c| **c != 0)
        .map(|c| char::from(*c))
        .collect()
}

/// A time, or now where the field is empty (some tools leave it so).
fn time(b: &[u8]) -> Time {
    Some(Time::read(b))
        .filter(|t| t.is_set())
        .unwrap_or_else(Time::now)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    what: &'static str,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], what: &'static str) -> Self {
        Self { bytes, at: 0, what }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let out = self
            .at
            .checked_add(n)
            .and_then(|end| self.bytes.get(self.at..end))
            .ok_or_else(|| format!("This {} file ends early.", self.what))?;
        self.at += n;
        Ok(out)
    }

    fn number(&mut self) -> Result<usize, String> {
        Ok(u32_at(self.take(4)?, 0) as usize)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Psu,
    Max,
    Cbs,
    SharkPort,
    Psv,
}

/// The format of a save file; None when it is none of them.
pub fn format_of(b: &[u8]) -> Option<Format> {
    if b.starts_with(b"Ps2PowerSave") {
        Some(Format::Max)
    } else if b.starts_with(b"CFU\0") {
        Some(Format::Cbs)
    } else if b.starts_with(b"\x0d\0\0\0SharkPortSave") {
        Some(Format::SharkPort)
    } else if b.starts_with(b"\0VSP") {
        Some(Format::Psv)
    } else {
        // A .psu starts with its folder's entry.
        (b.len() >= 512 * 3 && u32_at(b, 0) & DIR != 0 && b[0x40] != 0).then_some(Format::Psu)
    }
}

/// Reads a save file of any of the formats.
pub fn read_save(b: &[u8]) -> Result<Save, String> {
    match format_of(b) {
        Some(Format::Psu) => card::read_psu(b),
        Some(Format::Max) => read_max(b),
        Some(Format::Cbs) => read_cbs(b),
        Some(Format::SharkPort) => read_shark_port(b),
        Some(Format::Psv) => read_psv(b),
        None => Err(format!("This is not a PS2 save file ({EXTENSIONS}).")),
    }
}

fn file(name: &str, data: &[u8], created: Time, modified: Time) -> SaveFile {
    SaveFile::new(Entry::file(name, created, modified), data.to_vec())
}

fn no_folders(save: &str) -> String {
    format!("{save} has a folder inside it, and only files can be imported.")
}

/// A save from a folder of files (copied off a folder card or a USB stick).
pub fn from_files(folder: &str, files: Vec<(String, Vec<u8>)>) -> Result<Save, String> {
    let now = Time::now();
    let mut own = Vec::new();
    for (name, data) in files {
        // The emulator's own files beside the save's.
        if name.starts_with("_pcsx2_") {
            continue;
        }
        if name.chars().count() > NAME {
            return Err(format!("{name} is a longer name than a memory card takes."));
        }
        own.push(file(&name, &data, now, now));
    }
    if own.is_empty() {
        return Err(format!("{folder} has no files to import."));
    }
    if folder.chars().count() > NAME {
        return Err(format!(
            "{folder} is a longer name than a memory card takes."
        ));
    }
    Ok(Save::new(Entry::folder(folder, now, now), own))
}

// ── Action Replay Max (.max) ─────────────────────────────────────────────────

fn read_max(b: &[u8]) -> Result<Save, String> {
    let mut r = Reader::new(b, ".max");
    let head = r.take(0x5c)?;
    let folder = name(&head[16..48]);
    let (packed, count, length) = (
        u32_at(head, 80) as usize,
        u32_at(head, 84),
        u32_at(head, 88) as usize,
    );
    if length > TOO_MUCH {
        return Err("This .max file is damaged: its size is more than a card holds.".into());
    }
    // Some saves give the unpacked size where the packed one belongs.
    let body = if packed == length {
        &b[0x5c..]
    } else {
        r.take(packed.saturating_sub(4))?
    };
    let data = unpack_lzari(body, length);
    let now = Time::now();
    let mut files = Vec::new();
    let mut r = Reader::new(&data, ".max");
    for _ in 0..count {
        let size = r.number()?;
        let own = name(r.take(32)?);
        let content = r
            .take(size)
            .map_err(|_| format!("{own} in the .max file is cut short."))?;
        files.push(file(&own, content, now, now));
        r.at = (r.at + 8).next_multiple_of(16) - 8;
    }
    Ok(Save::new(Entry::folder(&folder, now, now), files))
}

/// Okumura's LZARI: a 4 KB window, and adaptive arithmetic coding of the characters and the places of repeats.
fn unpack_lzari(from: &[u8], length: usize) -> Vec<u8> {
    const WINDOW: usize = 4096;
    const MIN_MATCH: usize = 3;
    const MAX_MATCH: usize = 60;
    const SYMBOLS: usize = 256 + MAX_MATCH - MIN_MATCH + 1;
    const Q1: i64 = 1 << 15;
    const Q2: i64 = Q1 * 2;
    const Q3: i64 = Q1 * 3;

    struct Coder<'a> {
        from: &'a [u8],
        bit: usize,
        low: i64,
        high: i64,
        code: i64,
    }

    impl Coder<'_> {
        fn next(&mut self) -> i64 {
            let v = self
                .from
                .get(self.bit >> 3)
                .map_or(0, |b| b >> (7 - (self.bit & 7)) & 1);
            self.bit += 1;
            i64::from(v)
        }

        fn wanted(&self, total: i64) -> i64 {
            ((self.code - self.low + 1) * total - 1) / (self.high - self.low)
        }

        /// Goes on into the part from `from` to `to` of `total`.
        fn narrow(&mut self, from: i64, to: i64, total: i64) {
            let range = self.high - self.low;
            self.high = self.low + to * range / total;
            self.low += from * range / total;
            loop {
                let off = if self.low >= Q2 {
                    Q2
                } else if self.low >= Q1 && self.high <= Q3 {
                    Q1
                } else if self.high <= Q2 {
                    0
                } else {
                    return;
                };
                self.low = (self.low - off) * 2;
                self.high = (self.high - off) * 2;
                self.code = (self.code - off) * 2 + self.next();
            }
        }
    }

    // How often each character came, most frequent first, and the counts summed from the rarest up.
    let mut sums: Vec<i64> = (0..=SYMBOLS as i64).collect();
    let mut counts: Vec<i64> = vec![1; SYMBOLS + 1];
    counts[0] = 0;
    let mut characters: Vec<usize> = (0..=SYMBOLS).map(|i| i.saturating_sub(1)).collect();
    // Near places are likelier than far ones; summed from the farthest.
    let mut places = vec![0i64; WINDOW + 1];
    for i in (1..=WINDOW).rev() {
        places[i - 1] = places[i] + 10_000 / (200 + i as i64);
    }

    let mut c = Coder {
        from,
        bit: 0,
        low: 0,
        high: Q1 * 4,
        code: 0,
    };
    for _ in 0..17 {
        c.code = c.code * 2 + c.next();
    }

    let mut out: Vec<u8> = Vec::with_capacity(length);
    let mut window = [0u8; WINDOW];
    window[..WINDOW - MAX_MATCH].fill(b' ');
    let mut at = WINDOW - MAX_MATCH;
    while out.len() < length {
        let total = sums[SYMBOLS];
        let wanted = c.wanted(total);
        let i = sums[1..].partition_point(|s| *s <= wanted).min(SYMBOLS - 1) + 1;
        c.narrow(sums[i - 1], sums[i], total);
        let symbol = SYMBOLS + 1 - i;
        let character = characters[symbol];

        // The character moves up among those that came as often.
        if total >= Q1 - 1 {
            let mut sum = 0;
            for i in (1..=SYMBOLS).rev() {
                sums[SYMBOLS - i] = sum;
                counts[i] = (counts[i] + 1) >> 1;
                sum += counts[i];
            }
            sums[SYMBOLS] = sum;
        }
        let mut to = symbol;
        while counts[to - 1] == counts[symbol] {
            to -= 1;
        }
        characters.swap(to, symbol);
        counts[to] += 1;
        for s in &mut sums[SYMBOLS - to + 1..] {
            *s += 1;
        }

        if character < 256 {
            out.push(character as u8);
            window[at] = character as u8;
            at = (at + 1) % WINDOW;
            continue;
        }
        let total = places[0];
        let wanted = c.wanted(total);
        let place = places[1..].partition_point(|p| *p > wanted).min(WINDOW - 1);
        c.narrow(places[place + 1], places[place], total);
        let base = at + WINDOW * 2 - place - 1;
        for k in 0..character - 256 + MIN_MATCH {
            if out.len() == length {
                break;
            }
            let v = window[(base + k) % WINDOW];
            out.push(v);
            window[at] = v;
            at = (at + 1) % WINDOW;
        }
    }
    out
}

// ── CodeBreaker (.cbs) ───────────────────────────────────────────────────────

/// The RC4 state CodeBreaker's saves are encrypted with: the table itself, with no key.
#[rustfmt::skip]
const CBS_STATE: [u8; 256] = [
    0x5f, 0x1f, 0x85, 0x6f, 0x31, 0xaa, 0x3b, 0x18, 0x21, 0xb9, 0xce, 0x1c, 0x07, 0x4c, 0x9c, 0xb4,
    0x81, 0xb8, 0xef, 0x98, 0x59, 0xae, 0xf9, 0x26, 0xe3, 0x80, 0xa3, 0x29, 0x2d, 0x73, 0x51, 0x62,
    0x7c, 0x64, 0x46, 0xf4, 0x34, 0x1a, 0xf6, 0xe1, 0xba, 0x3a, 0x0d, 0x82, 0x79, 0x0a, 0x5c, 0x16,
    0x71, 0x49, 0x8e, 0xac, 0x8c, 0x9f, 0x35, 0x19, 0x45, 0x94, 0x3f, 0x56, 0x0c, 0x91, 0x00, 0x0b,
    0xd7, 0xb0, 0xdd, 0x39, 0x66, 0xa1, 0x76, 0x52, 0x13, 0x57, 0xf3, 0xbb, 0x4e, 0xe5, 0xdc, 0xf0,
    0x65, 0x84, 0xb2, 0xd6, 0xdf, 0x15, 0x3c, 0x63, 0x1d, 0x89, 0x14, 0xbd, 0xd2, 0x36, 0xfe, 0xb1,
    0xca, 0x8b, 0xa4, 0xc6, 0x9e, 0x67, 0x47, 0x37, 0x42, 0x6d, 0x6a, 0x03, 0x92, 0x70, 0x05, 0x7d,
    0x96, 0x2f, 0x40, 0x90, 0xc4, 0xf1, 0x3e, 0x3d, 0x01, 0xf7, 0x68, 0x1e, 0xc3, 0xfc, 0x72, 0xb5,
    0x54, 0xcf, 0xe7, 0x41, 0xe4, 0x4d, 0x83, 0x55, 0x12, 0x22, 0x09, 0x78, 0xfa, 0xde, 0xa7, 0x06,
    0x08, 0x23, 0xbf, 0x0f, 0xcc, 0xc1, 0x97, 0x61, 0xc5, 0x4a, 0xe6, 0xa0, 0x11, 0xc2, 0xea, 0x74,
    0x02, 0x87, 0xd5, 0xd1, 0x9d, 0xb7, 0x7e, 0x38, 0x60, 0x53, 0x95, 0x8d, 0x25, 0x77, 0x10, 0x5e,
    0x9b, 0x7f, 0xd8, 0x6e, 0xda, 0xa2, 0x2e, 0x20, 0x4f, 0xcd, 0x8f, 0xcb, 0xbe, 0x5a, 0xe0, 0xed,
    0x2c, 0x9a, 0xd4, 0xe2, 0xaf, 0xd0, 0xa9, 0xe8, 0xad, 0x7a, 0xbc, 0xa8, 0xf2, 0xee, 0xeb, 0xf5,
    0xa6, 0x99, 0x28, 0x24, 0x6c, 0x2b, 0x75, 0x5d, 0xf8, 0xd3, 0x86, 0x17, 0xfb, 0xc0, 0x7b, 0xb3,
    0x58, 0xdb, 0xc7, 0x4b, 0xff, 0x04, 0x50, 0xe9, 0x88, 0x69, 0xc9, 0x2a, 0xab, 0xfd, 0x5b, 0x1b,
    0x8a, 0xd9, 0xec, 0x27, 0x44, 0x0e, 0x33, 0xc8, 0x6b, 0x93, 0x32, 0x48, 0xb6, 0x30, 0x43, 0xa5,
];

/// Encrypts, and decrypts the same way.
fn cbs_crypt(data: &[u8]) -> Vec<u8> {
    let mut s = CBS_STATE;
    let mut j = 0u8;
    data.iter()
        .enumerate()
        .map(|(k, b)| {
            let i = (k + 1) & 0xff;
            j = j.wrapping_add(s[i]);
            s.swap(i, usize::from(j));
            b ^ s[usize::from(s[i].wrapping_add(s[usize::from(j)]))]
        })
        .collect()
}

fn read_cbs(b: &[u8]) -> Result<Save, String> {
    let mut r = Reader::new(b, ".cbs");
    r.take(8)?;
    let length = r.number()?;
    if length < 92 + 32 || length > b.len() {
        return Err("This .cbs file's header is not one Studio reads.".into());
    }
    let (head, body) = b.split_at(length);
    let folder = name(&head[20..52]);
    let (created, modified) = (time(&head[52..60]), time(&head[60..68]));
    let body = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(&cbs_crypt(body), TOO_MUCH)
        .map_err(|_| "This .cbs file's data does not unpack.")?;
    let mut r = Reader::new(&body, ".cbs");
    let mut files = Vec::new();
    while r.at < body.len() {
        let h = r.take(64)?;
        let own = name(&h[32..64]);
        if u32_at(h, 20) & FILE == 0 {
            return Err(no_folders(&folder));
        }
        let data = r
            .take(u32_at(h, 16) as usize)
            .map_err(|_| format!("{own} in the .cbs file is cut short."))?;
        files.push(file(&own, data, time(&h[..8]), time(&h[8..16])));
    }
    Ok(Save::new(Entry::folder(&folder, created, modified), files))
}

// ── SharkPort and X-Port (.sps, .xps) ────────────────────────────────────────

fn read_shark_port(b: &[u8]) -> Result<Save, String> {
    struct Head {
        name: String,
        length: usize,
        mode: u32,
        created: Time,
        modified: Time,
    }
    fn head(r: &mut Reader) -> Result<Head, String> {
        let at = r.at;
        let length = u16_at(r.take(2)?, 0);
        if length < 98 {
            return Err("This SharkPort file has a header that is too short.".into());
        }
        r.at = at;
        let h = r.take(length)?;
        Ok(Head {
            name: name(&h[2..66]),
            length: u32_at(h, 66) as usize,
            // Its bytes are swapped.
            mode: u32::from(h[0x4e]) << 8 | u32::from(h[0x4f]),
            created: time(&h[82..90]),
            modified: time(&h[90..98]),
        })
    }
    let mut r = Reader::new(b, "SharkPort");
    r.take(17 + 4)?;
    // The folder's name, a date and a comment, then the length of what follows.
    for _ in 0..3 {
        let n = r.number()?;
        r.take(n)?;
    }
    r.number()?;
    let dir = head(&mut r)?;
    if dir.mode & DIR == 0 || dir.length < 2 {
        return Err("This SharkPort file's folder entry is damaged.".into());
    }
    let mut files = Vec::new();
    for _ in 2..dir.length {
        let f = head(&mut r)?;
        if f.mode & FILE == 0 {
            return Err(no_folders(&dir.name));
        }
        files.push(file(&f.name, r.take(f.length)?, f.created, f.modified));
    }
    Ok(Save::new(
        Entry::folder(&dir.name, dir.created, dir.modified),
        files,
    ))
}

// ── The PS3's exports (.psv) ─────────────────────────────────────────────────

fn read_psv(b: &[u8]) -> Result<Save, String> {
    let mut r = Reader::new(b, ".psv");
    let head = r.take(64)?;
    if u32_at(head, 4) != 0 {
        return Err("This .psv file is of a version Studio does not read.".into());
    }
    match u32_at(head, 60) {
        2 => {}
        1 => {
            return Err(
                "This .psv file holds a PS1 save, and only PS2 saves go on a PS2 memory card."
                    .into(),
            );
        }
        _ => return Err("This .psv file holds neither a PS1 nor a PS2 save.".into()),
    }
    let count = u32_at(r.take(40)?, 36);
    let dir = r.take(56)?;
    let folder = name(&dir[24..56]);
    if u32_at(dir, 20) & DIR == 0 {
        return Err("This .psv file's folder entry is damaged.".into());
    }
    let mut files = Vec::new();
    for _ in 0..count {
        let h = r.take(60)?;
        let own = name(&h[24..56]);
        if u32_at(h, 20) & DIR != 0 {
            return Err(no_folders(&folder));
        }
        let (at, size) = (u32_at(h, 56) as usize, u32_at(h, 16) as usize);
        let data = b
            .get(at..at.saturating_add(size))
            .ok_or_else(|| format!("{own} in the .psv file is cut short."))?;
        files.push(file(&own, data, time(&h[..8]), time(&h[8..16])));
    }
    Ok(Save::new(
        Entry::folder(&folder, time(&dir[..8]), time(&dir[8..16])),
        files,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A save of two files packed by mymc+'s own LZARI encoder (the pack's test has the same).
    const MAX: &str = "UHMyUG93ZXJTYXZlAAAAAEJBU0xVUy0xMjM0NVRFU1QAAAAAAAAAAAAAAAAAAAAAVGVzdAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\
         AAAAAACMAQAAAgAAADgGAAD//Vh/Glf7jbNhpgZHf9gTMP/fSFfUlMoJhqGbq6v629o6WzKHlHSVQA8iLFEHA1z5CfyyRENeaTXY\
         ZvuH7X+8psMeAkqmhBXyhbhJO2PHCT6g8EfUOZvzFLYfoj6sMD2MZ2D4I1m4gJvB40yn1j15SZfoy3KVDShIgoHDRWkBkVNlCsTe\
         ZCuZV7MfvwJ66GGDfrR/pB18aqWzVX43+3pAFvsctAlHtxdN/YATzsrshR4xitUXXCZD4yzrWH0RGANQhJOtQTxNX4vHokCoE8TT\
         oL3U8WdG7U9RXwfs9shOSSkQnQ2NNWlXcVs5wofMurB0L9x4l8SFHtZrMvepSHsXIbUeABSARjFCImDnvonpRY8mJmQgstLNk1q8\
         8vK6EGMZhlTcXHtbpabx56xCJYiav1u0fq9OwEvWLhV6CaR6YboAH9tqBMtSSQLmzuhufnQOmBBOu2ZjUxLbxZbJyfWr8eB9QODd\
         G92BG/A4utkrHA04/Dxca78VJzqF6Dl+iW0AuU/z99+3QA==";

    fn from_base64(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let (mut bits, mut n) = (0u32, 0);
        for c in text.bytes() {
            let v = match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => break,
            };
            bits = bits << 6 | u32::from(v);
            n += 6;
            if n >= 8 {
                n -= 8;
                out.push((bits >> n) as u8);
            }
        }
        out
    }

    const WHEN: Time = Time {
        year: 2004,
        month: 11,
        day: 2,
        hour: 12,
        minute: 30,
        second: 15,
    };

    fn tod() -> Vec<u8> {
        let mut out = vec![0; 8];
        WHEN.write(&mut out);
        out
    }

    fn text(s: &str, length: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(length, 0);
        out
    }

    fn le32(v: usize) -> Vec<u8> {
        (v as u32).to_le_bytes().to_vec()
    }

    fn files() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("icon.sys", (0..300).map(|i| i as u8).collect()),
            ("DATA", b"save data ".repeat(50)),
        ]
    }

    fn check(save: &Save, name: &str) {
        assert_eq!(save.name(), name);
        let read: Vec<(&str, &[u8])> = save
            .files
            .iter()
            .map(|f| (f.name.as_str(), &f.data[..]))
            .collect();
        let files = files();
        let made: Vec<(&str, &[u8])> = files.iter().map(|f| (f.0, &f.1[..])).collect();
        assert_eq!(read, made);
    }

    #[test]
    fn reads_action_replay_max_saves() {
        let max = from_base64(MAX);
        assert_eq!(format_of(&max), Some(Format::Max));
        let save = read_save(&max).unwrap();
        assert_eq!(save.name(), "BASLUS-12345TEST");
        let sizes: Vec<_> = save.files.iter().map(|f| (&f.name[..], f.size)).collect();
        assert_eq!(sizes, [("icon.sys", 768), ("DATA", 740)]);
        assert!((0..256).all(|i| save.files[0].data[i] == i as u8));
        assert!(save.files[1].data.starts_with(b"hello save hello save "));
        assert_eq!(save.files[1].data[739], 7);
        assert!(read_save(&max[..0x50]).unwrap_err().contains("ends early"));
        // Cut or scrambled, it says so or reads something: it never fails otherwise.
        for n in (0x5c..max.len()).step_by(7) {
            let _ = read_save(&max[..n]);
            let mut bad = max.clone();
            bad[n] ^= 0x5a;
            let _ = read_save(&bad);
        }
    }

    #[test]
    fn reads_code_breaker_saves() {
        let mut body = Vec::new();
        for (name, data) in files() {
            body.extend(
                [
                    tod(),
                    tod(),
                    le32(data.len()),
                    vec![0x17, 0x84],
                    vec![0; 10],
                ]
                .concat(),
            );
            body.extend(text(name, 32));
            body.extend(data);
        }
        let packed = cbs_crypt(&miniz_oxide::deflate::compress_to_vec_zlib(&body, 6));
        let length = 92 + 32;
        let head = [
            text("CFU", 4),
            le32(0x1f),
            le32(length),
            le32(body.len()),
            le32(length + packed.len()),
            text("BESLES-99999SAVE", 32),
            tod(),
            tod(),
            vec![0; 8],
            le32(0x8427),
            vec![0; 12],
            text("Title", 32),
        ]
        .concat();
        assert_eq!(head.len(), length);
        assert_eq!(cbs_crypt(&cbs_crypt(&body)), body);
        let save = read_save(&[head.clone(), packed].concat()).unwrap();
        check(&save, "BESLES-99999SAVE");
        assert_eq!(save.files[1].entry.modified(), WHEN);
        let e = read_save(&[head, vec![1, 2, 3]].concat()).unwrap_err();
        assert!(e.contains("does not unpack"), "{e}");
    }

    #[test]
    fn reads_shark_port_saves() {
        let entry = |name: &str, length: usize, mode: u16| {
            [
                vec![98, 0],
                text(name, 64),
                le32(length),
                vec![0; 8],
                mode.to_be_bytes().to_vec(),
                vec![0; 2],
                tod(),
                tod(),
            ]
            .concat()
        };
        let long = |s: &str| [le32(s.len()), s.into()].concat();
        let mut body = entry("BASLUS-11111XPRT", 4, 0x8427);
        for (name, data) in files() {
            body.extend(entry(name, data.len(), 0x8417));
            body.extend(data);
        }
        let sps = [
            text("\x0d\0\0\0SharkPortSave", 17),
            le32(0),
            long("BASLUS-11111XPRT"),
            long("date"),
            long("comment"),
            le32(body.len()),
            body,
            le32(0),
        ]
        .concat();
        assert_eq!(format_of(&sps), Some(Format::SharkPort));
        let save = read_save(&sps).unwrap();
        check(&save, "BASLUS-11111XPRT");
        assert_eq!(save.files[1].entry.modified(), WHEN);
        assert!(read_save(&sps[..400]).is_err());
    }

    #[test]
    fn reads_the_ps3s_exports() {
        let info = |name: &str, size: usize, mode: usize| {
            [tod(), tod(), le32(size), le32(mode), text(name, 32)].concat()
        };
        let files = files();
        let mut at = 64 + 40 + 56 + files.len() * 60;
        let mut heads = Vec::new();
        for (name, data) in &files {
            heads.extend(info(name, data.len(), 0x8417));
            heads.extend(le32(at));
            at += data.len();
        }
        let of_type = |kind: usize| {
            [
                b"\0VSP".to_vec(),
                le32(0),
                vec![0; 48],
                le32(0x2c),
                le32(kind),
                vec![0; 36],
                le32(files.len()),
                info("BESCES-50000PS3", 0, 0x8427),
                heads.clone(),
                files.iter().flat_map(|f| f.1.clone()).collect(),
            ]
            .concat()
        };
        let save = read_save(&of_type(2)).unwrap();
        check(&save, "BESCES-50000PS3");
        assert_eq!(save.files[1].entry.modified(), WHEN);
        assert!(read_save(&of_type(1)).unwrap_err().contains("PS1"));
    }

    #[test]
    fn reads_psu_files_and_folders_and_refuses_the_rest() {
        let mut own: Vec<(String, Vec<u8>)> =
            files().into_iter().map(|f| (f.0.into(), f.1)).collect();
        own.push(("_pcsx2_index".into(), vec![1]));
        let save = from_files("BASLUS-22222FOLD", own).unwrap();
        let psu = card::write_psu(&save).unwrap();
        assert_eq!(format_of(&psu), Some(Format::Psu));
        check(&read_save(&psu).unwrap(), "BASLUS-22222FOLD");
        let e = read_save(&[0; 4000]).unwrap_err();
        assert!(e.contains("not a PS2 save"), "{e}");
        assert!(
            from_files("EMPTY", vec![])
                .unwrap_err()
                .contains("no files")
        );
        let long = "A".repeat(33);
        assert!(from_files(&long, vec![("a".into(), vec![])]).is_err());
    }
}
