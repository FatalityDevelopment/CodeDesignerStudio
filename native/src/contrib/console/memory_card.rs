//! The PS2 memory card's file system, for the Memory Card browser: read as far as a damaged card allows, and changed
//! only when every part of it reads.
//!
//! Pages are 512 bytes; most files keep each one with 16 spare bytes that hold its error-correcting code (ECC), some
//! leave those out. Two pages make a cluster. Page 0 is the superblock: the sizes, where the allocatable clusters
//! start, and a list of indirect clusters, which name the clusters of the FAT. A FAT entry has bit 31 set while its
//! cluster is in use, and the rest names the next one (all ones ends a chain); a deleted file only loses that bit.
//! Folders are rows of 512-byte entries. The root's first is ".", whose length counts the root's entries; every save
//! is a folder in it, whose own entry counts that folder's.
//!
//! The layout follows what Code Designer (`Ps2MemoryCard.cs`) and Ps2Emulator (`mcfs.rs`) read and write.

use std::fmt;

const PAGE: usize = 512;
const SPARE: usize = 16;
const ENTRY: usize = 512;
const MAGIC: &[u8] = b"Sony PS2 Memory Card Format ";
const IN_USE: u32 = 0x8000_0000;
const END: u32 = 0xffff_ffff;
/// The longest name a card's entry holds.
pub const NAME: usize = 32;
/// Folders inside a save, further down than any card has them.
const DEPTH: usize = 8;

mod mode {
    pub const FILE: u16 = 0x0010;
    pub const DIR: u16 = 0x0020;
    pub const EXISTS: u16 = 0x8000;
    /// A folder and a file as the console makes them: read, write, execute, and the bit it always sets.
    pub const NEW_DIR: u16 = EXISTS | DIR | 0x0407;
    pub const NEW_FILE: u16 = EXISTS | FILE | 0x0407;
    /// The root's "..".
    pub const ROOT_PARENT: u16 = EXISTS | DIR | 0x2406;
}

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o..o + 2].copy_from_slice(&v.to_le_bytes());
}

fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o..o + 4].copy_from_slice(&v.to_le_bytes());
}

// ── Times ────────────────────────────────────────────────────────────────────

/// A time as the PS2's clock keeps it: Japan's, whatever the console shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Time {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl Time {
    /// From the 8 bytes cards and hard disks keep.
    pub fn read(b: &[u8]) -> Self {
        Self {
            second: b[1],
            minute: b[2],
            hour: b[3],
            day: b[4],
            month: b[5],
            year: u16_at(b, 6),
        }
    }

    pub fn write(self, b: &mut [u8]) {
        b[..6].copy_from_slice(&[0, self.second, self.minute, self.hour, self.day, self.month]);
        put16(b, 6, self.year);
    }

    /// Whether it is a date at all (a field never set is all zero).
    pub fn is_set(self) -> bool {
        self.year > 0 && (1..=12).contains(&self.month) && (1..=31).contains(&self.day)
    }

    /// Now, in Japan.
    pub fn now() -> Self {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        Self::from_seconds(seconds + 9 * 3600)
    }

    /// This moment where the user is, for showing.
    pub fn local(self) -> Self {
        if !self.is_set() {
            return self;
        }
        local_time(Self::from_seconds(self.to_seconds() - 9 * 3600))
    }

    /// The fields' distance from 1970 in seconds, whatever their time zone (as folder cards write them).
    pub fn to_seconds(self) -> i64 {
        // Days from a date (Howard Hinnant's algorithm).
        let (m, d) = (
            i64::from(self.month.clamp(1, 12)),
            i64::from(self.day.clamp(1, 31)),
        );
        let y = i64::from(self.year) - i64::from(m <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
        let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
        days * 86_400
            + i64::from(self.hour) * 3600
            + i64::from(self.minute) * 60
            + i64::from(self.second)
    }

    pub fn from_seconds(seconds: i64) -> Self {
        let rest = seconds.rem_euclid(86_400);
        let z = seconds.div_euclid(86_400) + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        Self {
            year: (yoe + era * 400 + i64::from(month <= 2)).clamp(0, i64::from(u16::MAX)) as u16,
            month: month as u8,
            day: (doy - (153 * mp + 2) / 5 + 1) as u8,
            hour: (rest / 3600) as u8,
            minute: (rest / 60 % 60) as u8,
            second: (rest % 60) as u8,
        }
    }
}

/// A time in UTC as this machine's clock had it, summer time included.
#[cfg(windows)]
fn local_time(utc: Time) -> Time {
    /// SYSTEMTIME: year, month, day of the week, day, hour, minute, second, milliseconds.
    type SystemTime = [u16; 8];
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SystemTimeToTzSpecificLocalTime(
            zone: *const std::ffi::c_void,
            utc: *const SystemTime,
            local: *mut SystemTime,
        ) -> i32;
    }
    let from: SystemTime = [
        utc.year,
        utc.month.into(),
        0,
        utc.day.into(),
        utc.hour.into(),
        utc.minute.into(),
        utc.second.into(),
        0,
    ];
    let mut to: SystemTime = [0; 8];
    // SAFETY: both live through the call; no zone means the machine's own.
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &from, &mut to) } == 0 {
        return utc;
    }
    Time {
        year: to[0],
        month: to[1] as u8,
        day: to[3] as u8,
        hour: to[4] as u8,
        minute: to[5] as u8,
        second: to[6] as u8,
    }
}

#[cfg(not(windows))]
fn local_time(utc: Time) -> Time {
    utc
}

impl fmt::Display for Time {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.is_set() {
            return f.write_str("no date");
        }
        write!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }
}

// ── Entries and saves ────────────────────────────────────────────────────────

/// A folder's entry, kept as its 512 bytes so that what Studio does not know in it stays.
#[derive(Clone, PartialEq, Eq)]
pub struct Entry {
    raw: Box<[u8; ENTRY]>,
}

impl fmt::Debug for Entry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({:04x}, {} at {:x})",
            self.name(),
            self.mode(),
            self.length(),
            self.cluster()
        )
    }
}

impl Entry {
    /// `raw` is 512 bytes.
    pub fn parse(raw: &[u8]) -> Self {
        let mut own = Box::new([0; ENTRY]);
        own.copy_from_slice(&raw[..ENTRY]);
        Self { raw: own }
    }

    fn new(name: &str, mode: u16, created: Time, modified: Time) -> Self {
        let mut raw = Box::new([0; ENTRY]);
        put16(&mut raw[..], 0, mode);
        created.write(&mut raw[8..16]);
        modified.write(&mut raw[24..32]);
        for (to, from) in raw[64..64 + NAME].iter_mut().zip(name.chars()) {
            *to = u8::try_from(from).unwrap_or(b'_');
        }
        Self { raw }
    }

    pub fn folder(name: &str, created: Time, modified: Time) -> Self {
        Self::new(name, mode::NEW_DIR, created, modified)
    }

    pub fn file(name: &str, created: Time, modified: Time) -> Self {
        Self::new(name, mode::NEW_FILE, created, modified)
    }

    pub fn raw(&self) -> &[u8] {
        &self.raw[..]
    }

    fn mode(&self) -> u16 {
        u16_at(&self.raw[..], 0)
    }

    /// Bytes for a file, entries for a folder.
    fn length(&self) -> usize {
        u32_at(&self.raw[..], 4) as usize
    }

    fn cluster(&self) -> u32 {
        u32_at(&self.raw[..], 16)
    }

    fn place(&mut self, length: usize, cluster: u32, parent_entry: usize) {
        put32(&mut self.raw[..], 4, length as u32);
        put32(&mut self.raw[..], 16, cluster);
        put32(&mut self.raw[..], 20, parent_entry as u32);
    }

    pub fn created(&self) -> Time {
        Time::read(&self.raw[8..16])
    }

    pub fn modified(&self) -> Time {
        Time::read(&self.raw[24..32])
    }

    pub fn name(&self) -> String {
        self.raw[64..64 + NAME]
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| char::from(*c))
            .collect()
    }

    fn exists(&self) -> bool {
        self.mode() & mode::EXISTS != 0
    }

    fn is_dir(&self) -> bool {
        self.exists() && self.mode() & mode::DIR != 0
    }

    fn is_file(&self) -> bool {
        self.exists() && self.mode() & mode::FILE != 0
    }

    fn is_dots(&self) -> bool {
        matches!(self.name().as_str(), "." | "..")
    }

    /// Whether it is more than a plain entry with a name and two times.
    pub fn is_special(&self) -> bool {
        let plain = Self::new(
            &self.name(),
            if self.is_dir() {
                mode::NEW_DIR
            } else {
                mode::NEW_FILE
            },
            self.created(),
            self.modified(),
        );
        let mut own = self.clone();
        own.place(0, 0, 0);
        own != plain
    }

    /// The same entry, wherever its content lies.
    fn same(&self, other: &Self) -> bool {
        let bare = |e: &Self| {
            let mut e = e.clone();
            e.place(0, 0, 0);
            e
        };
        bare(self) == bare(other)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveFile {
    pub entry: Entry,
    /// Its name, behind the folders of the save it is in ("DATA/slot1").
    pub name: String,
    /// What reads of it: shorter than `size` in a damaged card.
    pub data: Vec<u8>,
    pub size: usize,
}

impl SaveFile {
    pub fn new(entry: Entry, data: Vec<u8>) -> Self {
        Self {
            name: entry.name(),
            size: data.len(),
            entry,
            data,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Save {
    pub entry: Entry,
    pub files: Vec<SaveFile>,
    /// Folders inside it: games make none, some homebrew does.
    pub folders: usize,
    /// The clusters it takes, its folder's own with them.
    clusters: Vec<u32>,
    /// The room it takes on the card, in bytes.
    pub taken: usize,
}

impl PartialEq for Save {
    /// The same save, wherever on a card it lies.
    fn eq(&self, other: &Self) -> bool {
        self.entry.same(&other.entry)
            && self.folders == other.folders
            && self.files.len() == other.files.len()
            && self.files.iter().zip(&other.files).all(|(a, b)| {
                a.entry.same(&b.entry) && a.name == b.name && a.size == b.size && a.data == b.data
            })
    }
}

impl Save {
    pub fn new(entry: Entry, files: Vec<SaveFile>) -> Self {
        Self {
            entry,
            files,
            folders: 0,
            clusters: Vec::new(),
            taken: 0,
        }
    }

    pub fn name(&self) -> String {
        self.entry.name()
    }

    /// Whether this is its name. Two that differ only in case count as one: a folder card on Windows cannot keep both.
    pub fn is_called(&self, name: &str) -> bool {
        self.name().eq_ignore_ascii_case(name)
    }

    /// The title its icon.sys gives it, on one line.
    pub fn title(&self) -> Option<String> {
        self.files
            .iter()
            .find(|f| f.name.eq_ignore_ascii_case("icon.sys"))
            .and_then(|f| icon_title(&f.data))
    }

    /// The clusters it takes on a card with 1 KB clusters.
    pub fn clusters_needed(&self) -> usize {
        needed(self, 2 * PAGE)
    }
}

fn needed(save: &Save, cluster: usize) -> usize {
    (save.files.len() + 2).div_ceil(cluster / ENTRY)
        + save
            .files
            .iter()
            .map(|f| f.data.len().div_ceil(cluster))
            .sum::<usize>()
}

/// Whether `save` can be written to a card: names a card takes, each once, and every file whole.
fn check_save(save: &Save) -> Result<(), String> {
    if save.folders > 0 {
        return Err(format!(
            "{} has folders inside it, which Studio does not copy.",
            save.name()
        ));
    }
    let mut names = std::collections::HashSet::new();
    for name in std::iter::once(save.name()).chain(save.files.iter().map(|f| f.name.clone())) {
        if name.is_empty() || name == "." || name == ".." || name.contains('/') {
            return Err(format!("\"{name}\" is not a name a memory card takes."));
        }
    }
    for f in &save.files {
        if !names.insert(f.name.clone()) {
            return Err(format!("{} has two files called {}.", save.name(), f.name));
        }
        if f.data.len() != f.size {
            return Err(format!("{} does not read to its end.", f.name));
        }
    }
    Ok(())
}

/// What a card holds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Contents {
    pub saves: Vec<Save>,
    /// Files in the card's root, outside any save.
    pub loose: Vec<SaveFile>,
    /// The room for saves, and what is left of it, in bytes.
    pub room: usize,
    pub free: usize,
    /// What does not read. A card with any of these is shown, and never written.
    pub problems: Vec<String>,
    /// Worth knowing, and harmless.
    pub notes: Vec<String>,
}

// ── Titles ───────────────────────────────────────────────────────────────────

/// The title in an icon.sys: up to 68 bytes of Shift-JIS, with where its second line starts given apart.
pub fn icon_title(icon_sys: &[u8]) -> Option<String> {
    if !icon_sys.starts_with(b"PS2D") || icon_sys.len() < 192 + 68 {
        return None;
    }
    let text = &icon_sys[192..192 + 68];
    let (first, second) = match u16_at(icon_sys, 6) as usize {
        at @ 1..68 => text.split_at(at),
        _ => (text, &[][..]),
    };
    let lines: Vec<String> = [first, second]
        .into_iter()
        .map(|l| decode_shift_jis(l).trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    (!lines.is_empty()).then(|| lines.join(" "))
}

/// Shift-JIS up to its first zero. The full-width letters, digits and signs titles are written in come out as plain
/// ones. Kana are worked out here; for the kanji Windows has the table.
fn decode_shift_jis(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut at = 0;
    while let Some(&lead) = bytes.get(at).filter(|b| **b != 0) {
        at += 1;
        match lead {
            0x20..=0x7e => out.push(char::from(lead)),
            0xa1..=0xdf => out.extend(char::from_u32(0xff61 + u32::from(lead - 0xa1))),
            0x81..=0x9f | 0xe0..=0xfc => {
                let Some(&trail) = bytes.get(at).filter(|b| **b != 0) else {
                    break;
                };
                at += 1;
                match two_bytes(lead, trail) {
                    Some(c) => out.push(plain(c)),
                    None => out.push('\u{fffd}'),
                }
            }
            _ => out.push(' '),
        }
    }
    out
}

/// A full-width letter, digit or sign as the plain one.
fn plain(c: char) -> char {
    match c {
        '\u{3000}' => ' ',
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        _ => c,
    }
}

fn two_bytes(lead: u8, trail: u8) -> Option<char> {
    let code = u32::from(lead) << 8 | u32::from(trail);
    let from = |first: u32, to: u32| char::from_u32(to + code - first);
    match code {
        0x824f..=0x8258 => from(0x824f, '0' as u32),
        0x8260..=0x8279 => from(0x8260, 'A' as u32),
        0x8281..=0x829a => from(0x8281, 'a' as u32),
        0x829f..=0x82f1 => from(0x829f, 0x3041),
        0x8340..=0x837e => from(0x8340, 0x30a1),
        0x8380..=0x8396 => from(0x8380, 0x30e0),
        _ => SIGNS
            .iter()
            .find(|s| s.0 == code)
            .map(|s| s.1)
            .or_else(|| system_shift_jis([lead, trail])),
    }
}

/// The signs of Shift-JIS's first row that titles use.
const SIGNS: [(u32, char); 44] = [
    (0x8140, ' '),
    (0x8141, '、'),
    (0x8142, '。'),
    (0x8143, ','),
    (0x8144, '.'),
    (0x8145, '・'),
    (0x8146, ':'),
    (0x8147, ';'),
    (0x8148, '?'),
    (0x8149, '!'),
    (0x814d, '`'),
    (0x814f, '^'),
    (0x8151, '_'),
    (0x815b, 'ー'),
    (0x815c, '—'),
    (0x815d, '-'),
    (0x815e, '/'),
    (0x8160, '~'),
    (0x8162, '|'),
    (0x8163, '…'),
    (0x8165, '\''),
    (0x8166, '\''),
    (0x8167, '"'),
    (0x8168, '"'),
    (0x8169, '('),
    (0x816a, ')'),
    (0x816d, '['),
    (0x816e, ']'),
    (0x816f, '{'),
    (0x8170, '}'),
    (0x8175, '「'),
    (0x8176, '」'),
    (0x817b, '+'),
    (0x817c, '-'),
    (0x8181, '='),
    (0x8183, '<'),
    (0x8184, '>'),
    (0x818f, '¥'),
    (0x8190, '$'),
    (0x8193, '%'),
    (0x8194, '#'),
    (0x8195, '&'),
    (0x8196, '*'),
    (0x8197, '@'),
];

#[cfg(windows)]
fn system_shift_jis(pair: [u8; 2]) -> Option<char> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            from: *const u8,
            from_length: i32,
            to: *mut u16,
            to_length: i32,
        ) -> i32;
    }
    const SHIFT_JIS: u32 = 932;
    const ERR_INVALID_CHARS: u32 = 8;
    let mut wide = [0u16; 2];
    // SAFETY: both buffers live through the call, and their lengths are given.
    let n = unsafe {
        MultiByteToWideChar(
            SHIFT_JIS,
            ERR_INVALID_CHARS,
            pair.as_ptr(),
            2,
            wide.as_mut_ptr(),
            2,
        )
    };
    (n == 1).then(|| char::from_u32(u32::from(wide[0])))?
}

#[cfg(not(windows))]
fn system_shift_jis(_: [u8; 2]) -> Option<char> {
    None
}

// ── ECC ──────────────────────────────────────────────────────────────────────

/// Per byte: its column parities (bits 0-2 and 4-6), and in bit 7 its parity.
const PARITY: [u8; 256] = {
    let masks = [0x55u8, 0x33, 0x0f, 0x00, 0xaa, 0xcc, 0xf0, 0xff];
    let mut table = [0u8; 256];
    let mut b = 0;
    while b < 256 {
        let mut i = 0;
        while i < 8 {
            table[b] |= ((b as u8 & masks[i]).count_ones() as u8 & 1) << i;
            i += 1;
        }
        b += 1;
    }
    table
};

/// The code of 128 bytes: which column and which byte a single wrong bit is in can be told from it.
fn ecc(data: &[u8]) -> [u8; 3] {
    let (mut column, mut line0, mut line1) = (0u8, 0u8, 0u8);
    for (i, &byte) in data.iter().enumerate() {
        let p = PARITY[usize::from(byte)];
        column ^= p;
        if p & 0x80 != 0 {
            line0 ^= !(i as u8);
            line1 ^= i as u8;
        }
    }
    [!column & 0x77, !line0 & 0x7f, !line1 & 0x7f]
}

fn spare_of(page: &[u8]) -> [u8; SPARE] {
    let mut out = [0; SPARE];
    for (i, part) in page.chunks(128).enumerate() {
        out[i * 3..i * 3 + 3].copy_from_slice(&ecc(part));
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Checked {
    Good,
    Corrected,
    Bad,
}

/// Checks a page against its spare bytes, putting right a single wrong bit per 128 bytes as the console does.
fn check_page(page: &mut [u8], spare: &[u8]) -> Checked {
    // Written by a program that keeps no ECC: nothing to check against.
    if spare[..12].iter().all(|b| *b == 0) || spare[..12].iter().all(|b| *b == 0xff) {
        return Checked::Good;
    }
    let mut result = Checked::Good;
    for (i, part) in page.chunks_mut(128).enumerate() {
        let (now, kept) = (ecc(part), &spare[i * 3..i * 3 + 3]);
        let column = (now[0] ^ kept[0]) & 0x77;
        let line0 = (now[1] ^ kept[1]) & 0x7f;
        let line1 = (now[2] ^ kept[2]) & 0x7f;
        if column == 0 && line0 == 0 && line1 == 0 {
            continue;
        }
        let (columns, lines) = ((column >> 4) ^ (column & 7), line0 ^ line1);
        if lines == 0x7f && columns == 7 {
            part[usize::from(line1)] ^= 1 << (column >> 4);
        } else if columns.count_ones() + lines.count_ones() != 1 {
            return Checked::Bad;
        }
        result = Checked::Corrected;
    }
    result
}

// ── The card ─────────────────────────────────────────────────────────────────

/// A formatted card's image, with its FAT.
#[derive(Clone)]
pub struct Card {
    image: Vec<u8>,
    /// Bytes from one page to the next: 528 with the spare ones.
    stride: usize,
    /// Pages to a cluster.
    pages: usize,
    clusters: usize,
    first: usize,
    /// Clusters that may be handed out.
    limit: usize,
    root: u32,
    /// Where each part of the FAT is.
    fat_at: Vec<usize>,
    fat: Vec<u32>,
    /// What is wrong with the superblock and the FAT.
    problems: Vec<String>,
}

/// What reading a card finds on its way.
#[derive(Default)]
struct Walk {
    seen: Vec<bool>,
    corrected: usize,
    problems: Vec<String>,
}

impl Card {
    /// Reads the superblock and the FAT. The error says what the file is instead of a card Studio reads.
    pub fn open(image: Vec<u8>) -> Result<Self, String> {
        if image.len() < PAGE {
            return Err("This file is too short to be a memory card.".into());
        }
        if !image.starts_with(MAGIC) {
            return Err(if image[..PAGE].iter().all(|b| *b == 0xff)
                || image[..PAGE].iter().all(|b| *b == 0)
            {
                "This card is not formatted yet. The PS2's browser, or a game that saves, formats it."
            } else if image.starts_with(b"MC") && image.len() == 128 * 1024 {
                "This is a PlayStation (PS1) memory card. Studio reads PS2 cards."
            } else {
                "This is not a PS2 memory card."
            }
            .into());
        }
        let (page, pages) = (u16_at(&image, 40) as usize, u16_at(&image, 42) as usize);
        if page != PAGE || !matches!(pages, 1 | 2 | 4 | 8 | 16) {
            return Err(format!(
                "This card's pages are {page} bytes, {pages} to a cluster. Studio reads cards with pages of 512 bytes."
            ));
        }
        let clusters = u32_at(&image, 48) as usize;
        let all_pages = clusters.saturating_mul(pages);
        let mut problems = Vec::new();
        let short = image.len() < all_pages.saturating_mul(PAGE);
        // A file cut short is told by what its length is a multiple of.
        let has_spare = image.len() >= all_pages.saturating_mul(PAGE + SPARE)
            || short
                && (image.len().is_multiple_of(PAGE + SPARE) || !image.len().is_multiple_of(PAGE));
        let stride = if has_spare { PAGE + SPARE } else { PAGE };
        if short {
            problems.push("The file is shorter than the card it holds.".into());
        }
        // From here on nothing is larger than the file, whatever the superblock says.
        let clusters = clusters.min(image.len() / (stride * pages));
        let first = (u32_at(&image, 52) as usize).min(clusters);
        let end = match u32_at(&image, 56) as usize {
            0 => clusters - first,
            n => n.min(clusters - first),
        };
        if first == 0 || end == 0 {
            return Err("This card's superblock is damaged: it has no room for saves.".into());
        }
        let mut card = Self {
            stride,
            pages,
            clusters,
            first,
            // The console leaves what is past each full thousand for blocks that go bad.
            limit: end.min(clusters / 1000 * 1000 + 1).max(1),
            root: u32_at(&image, 60),
            fat_at: Vec::new(),
            fat: Vec::new(),
            problems: Vec::new(),
            image,
        };
        if card.clusters < 1000 {
            card.limit = end;
        }
        let mut walk = Walk::default();
        let per = card.cluster_size() / 4;
        let parts = end.div_ceil(per);
        'lists: for i in 0..32 {
            if card.fat_at.len() == parts {
                break;
            }
            let at = u32_at(&card.image, 80 + i * 4) as usize;
            if at == 0 || at >= card.clusters {
                break;
            }
            let list = card.read_cluster(at, "the FAT's list", &mut walk);
            for j in 0..per {
                if card.fat_at.len() == parts {
                    break 'lists;
                }
                let part = u32_at(&list, j * 4) as usize;
                if part == 0 || part >= card.clusters {
                    break 'lists;
                }
                card.fat_at.push(part);
            }
        }
        if card.fat_at.len() < parts {
            walk.problems
                .push("Part of the card's FAT is missing.".into());
        }
        for at in card.fat_at.clone() {
            let part = card.read_cluster(at, "the FAT", &mut walk);
            card.fat.extend((0..per).map(|k| u32_at(&part, k * 4)));
        }
        card.fat.resize(end, END);
        problems.append(&mut walk.problems);
        // While the console replaces a block it keeps a copy in a spare one, with its number in another; found there,
        // it puts the copy back at the next start, over anything written since.
        let blocks = card.clusters * card.pages / 16;
        let pending = (u32_at(&card.image, 68) as usize)
            .checked_mul(16 * card.stride)
            .and_then(|at| card.image.get(at..at + 8))
            .is_some_and(|b| {
                let (a, b) = (u32_at(b, 0), u32_at(b, 4));
                a == b && a != 0 && (a as usize) < blocks
            });
        if pending {
            problems.push(
                "The console was interrupted while it wrote to this card, and repairs it when it starts next.".into(),
            );
        }
        card.problems = problems;
        Ok(card)
    }

    pub fn image(&self) -> &[u8] {
        &self.image
    }

    pub fn has_ecc(&self) -> bool {
        self.stride > PAGE
    }

    /// The card's own size, without spare bytes.
    pub fn capacity(&self) -> usize {
        self.clusters * self.cluster_size()
    }

    fn cluster_size(&self) -> usize {
        self.pages * PAGE
    }

    fn read_cluster(&self, cluster: usize, what: &str, walk: &mut Walk) -> Vec<u8> {
        let mut out = vec![0; self.cluster_size()];
        for (i, to) in out.chunks_mut(PAGE).enumerate() {
            let at = (cluster * self.pages + i) * self.stride;
            let Some(from) = self.image.get(at..at + self.stride) else {
                walk.problems
                    .push(format!("{what} is past the end of the file."));
                continue;
            };
            to.copy_from_slice(&from[..PAGE]);
            if self.has_ecc() {
                match check_page(to, &from[PAGE..]) {
                    Checked::Good => {}
                    Checked::Corrected => walk.corrected += 1,
                    Checked::Bad => walk
                        .problems
                        .push(format!("{what} has a page that fails its check (ECC).")),
                }
            }
        }
        out
    }

    fn write_cluster(&mut self, cluster: usize, data: &[u8]) {
        for (i, from) in data.chunks(PAGE).enumerate() {
            let at = (cluster * self.pages + i) * self.stride;
            self.image[at..at + PAGE].copy_from_slice(from);
            if self.has_ecc() {
                self.image[at + PAGE..at + PAGE + SPARE].copy_from_slice(&spare_of(from));
            }
        }
    }

    /// The clusters from `start` on, at least `need` of them unless something is wrong.
    fn chain(&self, start: u32, need: usize, what: &str, walk: &mut Walk) -> Vec<u32> {
        let mut out = Vec::new();
        let mut next = start;
        let wrong = loop {
            if next == END {
                break None;
            }
            let Some(&link) = self.fat.get(next as usize) else {
                break Some("leads past the end of the card");
            };
            if walk.seen[next as usize] {
                break Some("runs into clusters that are already taken");
            }
            if link & IN_USE == 0 {
                break Some("runs into clusters marked free");
            }
            walk.seen[next as usize] = true;
            out.push(next);
            next = if link == END { END } else { link & !IN_USE };
        };
        if let Some(wrong) = wrong {
            walk.problems.push(format!("{what} {wrong}."));
        } else if out.len() < need {
            walk.problems
                .push(format!("{what} ends before its size says."));
        }
        out
    }

    fn read_chain(&self, chain: &[u32], what: &str, walk: &mut Walk) -> Vec<u8> {
        chain
            .iter()
            .flat_map(|c| self.read_cluster(self.first + *c as usize, what, walk))
            .collect()
    }

    /// A folder's entries and its clusters.
    fn read_folder(
        &self,
        start: u32,
        count: usize,
        what: &str,
        walk: &mut Walk,
    ) -> (Vec<Entry>, Vec<u32>) {
        let chain = self.chain(
            start,
            count.div_ceil(self.cluster_size() / ENTRY),
            what,
            walk,
        );
        let entries = self
            .read_chain(&chain, what, walk)
            .chunks(ENTRY)
            .take(count)
            .map(Entry::parse)
            .collect();
        (entries, chain)
    }

    /// The root's entries and its clusters. Its first entry counts them.
    fn read_root(&self, walk: &mut Walk) -> (Vec<Entry>, Vec<u32>) {
        let what = "The card's list of saves";
        let count = if (self.root as usize) < self.fat.len() {
            // Read once only for the count: what is wrong with it is reported below.
            let head =
                self.read_cluster(self.first + self.root as usize, what, &mut Walk::default());
            Entry::parse(&head[..ENTRY]).length()
        } else {
            0
        };
        if count < 2 {
            walk.problems.push(format!("{what} does not read."));
        }
        self.read_folder(self.root, count, what, walk)
    }

    fn read_file(
        &self,
        entry: Entry,
        name: String,
        clusters: &mut Vec<u32>,
        walk: &mut Walk,
    ) -> SaveFile {
        let size = entry.length();
        let mut data = Vec::new();
        if size > 0 {
            let chain = self.chain(
                entry.cluster(),
                size.div_ceil(self.cluster_size()),
                &name,
                walk,
            );
            data = self.read_chain(&chain, &name, walk);
            data.truncate(size);
            clusters.extend(chain);
        }
        SaveFile {
            entry,
            name,
            data,
            size,
        }
    }

    fn read_save(
        &self,
        save: &mut Save,
        folder: &Entry,
        prefix: &str,
        depth: usize,
        walk: &mut Walk,
    ) {
        let what = format!("The folder {}{prefix}", save.name());
        let (entries, chain) = self.read_folder(folder.cluster(), folder.length(), &what, walk);
        save.clusters.extend(chain);
        for e in entries {
            if e.is_dots() {
                continue;
            }
            let name = format!("{}{}", prefix.trim_start_matches('/'), e.name());
            if e.is_file() {
                let mut clusters = std::mem::take(&mut save.clusters);
                save.files
                    .push(self.read_file(e, name, &mut clusters, walk));
                save.clusters = clusters;
            } else if e.is_dir() {
                save.folders += 1;
                if depth == DEPTH {
                    walk.problems
                        .push(format!("{what} has folders in folders without end."));
                } else {
                    self.read_save(save, &e, &format!("/{name}/"), depth + 1, walk);
                }
            }
        }
    }

    /// Everything on the card, as far as it reads.
    pub fn contents(&self) -> Contents {
        let mut walk = Walk {
            seen: vec![false; self.fat.len()],
            problems: self.problems.clone(),
            ..Walk::default()
        };
        let mut out = Contents::default();
        let (root, _) = self.read_root(&mut walk);
        for entry in root {
            if entry.is_dots() {
                continue;
            }
            if entry.is_dir() {
                let mut save = Save::new(entry.clone(), Vec::new());
                self.read_save(&mut save, &entry, "", 0, &mut walk);
                save.taken = save.clusters.len() * self.cluster_size();
                out.saves.push(save);
            } else if entry.is_file() {
                let name = entry.name();
                out.loose
                    .push(self.read_file(entry, name, &mut Vec::new(), &mut walk));
            }
        }
        let size = self.cluster_size();
        let usable = &self.fat[..self.limit];
        out.room = self.limit * size;
        out.free = usable.iter().filter(|v| **v & IN_USE == 0).count() * size;
        let lost = usable
            .iter()
            .zip(&walk.seen)
            .filter(|(v, seen)| **v & IN_USE != 0 && !**seen)
            .count()
            * size;
        if walk.corrected > 0 {
            out.notes.push(format!(
                "{} had a wrong bit, put right from the card's check codes.",
                count(walk.corrected, "page")
            ));
        }
        if !out.loose.is_empty() {
            out.notes.push(format!(
                "{} outside any save: {}.",
                count(out.loose.len(), "file"),
                out.loose
                    .iter()
                    .map(|f| f.name.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        if lost > 0 && walk.problems.is_empty() {
            out.notes.push(format!(
                "{} KB is taken by nothing on the card.",
                lost.div_ceil(1024)
            ));
        }
        out.problems = walk.problems;
        out
    }

    // ── Changes, on a card without problems ──────────────────────────────────

    fn allocate(&mut self, count: usize) -> Result<Vec<u32>, String> {
        let out: Vec<u32> = (0..self.limit as u32)
            .filter(|c| self.fat[*c as usize] & IN_USE == 0)
            .take(count)
            .collect();
        if out.len() < count {
            return Err("There is not enough room on the card.".into());
        }
        for (i, c) in out.iter().enumerate() {
            self.fat[*c as usize] = out.get(i + 1).map_or(END, |n| IN_USE | n);
        }
        Ok(out)
    }

    fn write_data(&mut self, chain: &[u32], data: &[u8]) {
        let size = self.cluster_size();
        for (c, part) in chain.iter().zip(data.chunks(size)) {
            let mut whole = part.to_vec();
            whole.resize(size, 0);
            self.write_cluster(self.first + *c as usize, &whole);
        }
    }

    fn write_folder(&mut self, chain: &[u32], entries: &[Entry]) {
        let bytes: Vec<u8> = entries.iter().flat_map(|e| e.raw().to_vec()).collect();
        self.write_data(chain, &bytes);
    }

    /// Writes the parts of the FAT that changed.
    fn write_fat(&mut self) {
        let per = self.cluster_size() / 4;
        for (i, at) in self.fat_at.clone().into_iter().enumerate() {
            let old = self.read_cluster(at, "", &mut Walk::default());
            let mut new = old.clone();
            for (k, v) in self.fat.iter().skip(i * per).take(per).enumerate() {
                put32(&mut new, k * 4, *v);
            }
            if new != old {
                self.write_cluster(at, &new);
            }
        }
    }

    fn root_for_change(&self) -> (Vec<Entry>, Vec<u32>) {
        self.read_root(&mut Walk {
            seen: vec![false; self.fat.len()],
            ..Walk::default()
        })
    }

    fn delete(&mut self, save: &Save) -> Result<(), String> {
        let (mut root, chain) = self.root_for_change();
        let entry = root
            .iter_mut()
            .find(|e| e.is_dir() && !e.is_dots() && **e == save.entry)
            .ok_or_else(|| format!("{} is not on the card.", save.name()))?;
        // As the console does it: only the bits that say "in use" go.
        let mode = entry.mode() & !mode::EXISTS;
        put16(&mut entry.raw[..], 0, mode);
        for c in &save.clusters {
            self.fat[*c as usize] &= !IN_USE;
        }
        self.write_folder(&chain, &root);
        self.write_fat();
        Ok(())
    }

    fn add(&mut self, save: &Save) -> Result<(), String> {
        let size = self.cluster_size();
        let (mut root, mut root_chain) = self.root_for_change();
        // A deleted entry's place, or a new one at the end.
        let slot = root
            .iter()
            .position(|e| !e.exists() && !e.is_dots())
            .unwrap_or(root.len());
        let grows = slot == root.len() && root.len() == root_chain.len() * (size / ENTRY);
        let need = needed(save, size) + usize::from(grows);
        let free = self.fat[..self.limit]
            .iter()
            .filter(|v| **v & IN_USE == 0)
            .count();
        if need > free {
            return Err(format!(
                "{} needs {} KB, and the card has {} KB free.",
                save.name(),
                (need * size).div_ceil(1024),
                free * size / 1024
            ));
        }
        if grows {
            let new = self.allocate(1)?[0];
            if let Some(last) = root_chain.last() {
                self.fat[*last as usize] = IN_USE | new;
            }
            root_chain.push(new);
        }
        let folder = self.allocate((save.files.len() + 2).div_ceil(size / ENTRY))?;
        let (created, modified) = (save.entry.created(), save.entry.modified());
        // "." leads to the folder's own entry: the cluster its parent starts at, and its place there.
        let mut dot = Entry::folder(".", created, modified);
        dot.place(0, self.root, slot);
        let mut entries = vec![dot, Entry::folder("..", created, modified)];
        for f in &save.files {
            let chain = self.allocate(f.data.len().div_ceil(size))?;
            self.write_data(&chain, &f.data);
            let mut e = f.entry.clone();
            e.place(f.data.len(), chain.first().copied().unwrap_or(END), 0);
            entries.push(e);
        }
        self.write_folder(&folder, &entries);
        let mut entry = save.entry.clone();
        entry.place(entries.len(), folder[0], 0);
        if slot < root.len() {
            root[slot] = entry;
        } else {
            root.push(entry);
        }
        let (count, cluster) = (root.len(), root[0].cluster());
        root[0].place(count, cluster, 0);
        Time::now().write(&mut root[0].raw[24..32]);
        self.write_folder(&root_chain, &root);
        self.write_fat();
        Ok(())
    }
}

fn count(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

#[derive(Clone, Debug)]
pub enum Change {
    /// The save called this.
    Delete(String),
    /// A save to put on the card, in the place of one with its name when `replace`.
    Add { save: Box<Save>, replace: bool },
}

impl Change {
    /// Checks the change against what the card holds, and gives what it holds afterwards.
    pub fn expected(&self, before: &Contents) -> Result<Vec<Save>, String> {
        if let Some(p) = before.problems.first() {
            return Err(format!("This card is damaged, so it is not written. {p}"));
        }
        let mut saves = before.saves.clone();
        let gone = match self {
            Change::Delete(name) => name.clone(),
            Change::Add { save, .. } => save.name(),
        };
        let goes = |s: &Save| match self {
            Change::Delete(name) => s.name() == *name,
            Change::Add { save, .. } => s.is_called(&save.name()),
        };
        let had = saves.iter().filter(|s| goes(s)).count();
        if had > 1 {
            return Err(format!("The card has {had} saves called {gone}."));
        }
        saves.retain(|s| !goes(s));
        match self {
            Change::Delete(_) if had == 0 => return Err(format!("{gone} is not on the card.")),
            Change::Delete(_) => {}
            Change::Add { save, replace } => {
                check_save(save)?;
                if had == 1 && !replace {
                    return Err(format!("{gone} is already on the card."));
                }
                saves.push((**save).clone());
            }
        }
        Ok(saves)
    }
}

/// Whether two lists hold the same saves, in any order.
pub fn same_saves(a: &[Save], b: &[Save]) -> bool {
    a.len() == b.len() && a.iter().all(|s| b.contains(s))
}

/// The card with `change` made. What comes out has been read again: the change is there, and every other save is as
/// it was.
pub fn change(card: &Card, change: &Change) -> Result<Card, String> {
    let before = card.contents();
    let expected = change.expected(&before)?;
    let mut new = card.clone();
    match change {
        Change::Delete(name) => {
            if let Some(save) = before.saves.iter().find(|s| s.name() == *name) {
                new.delete(save)?;
            }
        }
        Change::Add { save, .. } => {
            if let Some(save) = before.saves.iter().find(|s| s.is_called(&save.name())) {
                new.delete(save)?;
            }
            new.add(save)?;
        }
    }
    let read = Card::open(new.image)?;
    let after = read.contents();
    if !after.problems.is_empty()
        || !same_saves(&after.saves, &expected)
        || after.loose != before.loose
    {
        return Err(format!(
            "The changed card did not read back as it should, so nothing was written.{}",
            after
                .problems
                .first()
                .map(|p| format!(" {p}"))
                .unwrap_or_default()
        ));
    }
    Ok(read)
}

// ── .psu ─────────────────────────────────────────────────────────────────────

/// A file's data is filled up to 1 KB.
const PSU_ALIGN: usize = 1024;

/// A save as uLaunchELF, mymc and most tools keep one: its entry, "." and "..", then each file's entry and data.
pub fn write_psu(save: &Save) -> Result<Vec<u8>, String> {
    check_save(save)?;
    let (created, modified) = (save.entry.created(), save.entry.modified());
    let mut head = save.entry.clone();
    head.place(save.files.len() + 2, 0, 0);
    let mut out = head.raw().to_vec();
    for name in [".", ".."] {
        out.extend(Entry::folder(name, created, modified).raw());
    }
    for f in &save.files {
        let mut e = f.entry.clone();
        e.place(f.data.len(), 0, 0);
        out.extend(e.raw());
        let end = out.len() + f.data.len().next_multiple_of(PSU_ALIGN);
        out.extend(&f.data);
        out.resize(end, 0);
    }
    Ok(out)
}

pub fn read_psu(psu: &[u8]) -> Result<Save, String> {
    let head = psu
        .get(..ENTRY)
        .map(Entry::parse)
        .filter(|e| e.is_dir() && !e.is_dots() && !e.name().is_empty() && e.length() >= 2)
        .ok_or("This is not a .psu save.")?;
    let mut at = ENTRY * 3;
    let mut files = Vec::new();
    for _ in 2..head.length() {
        let entry = psu
            .get(at..at + ENTRY)
            .map(Entry::parse)
            .ok_or("This .psu file ends early.")?;
        if !entry.is_file() {
            return Err(format!(
                "This .psu file is damaged, or {} in it is a folder.",
                entry.name()
            ));
        }
        at += ENTRY;
        let data = psu
            .get(at..at.saturating_add(entry.length()))
            .ok_or_else(|| format!("This .psu file ends before {} does.", entry.name()))?;
        at += entry.length().next_multiple_of(PSU_ALIGN);
        files.push(SaveFile::new(entry, data.to_vec()));
    }
    let save = Save::new(head, files);
    check_save(&save)?;
    Ok(save)
}

// ── Formatting ───────────────────────────────────────────────────────────────

/// The megabytes of a card nothing was written to yet, and whether its file has ECC. None for anything else: only an
/// empty card may be formatted.
pub fn unformatted(image: &[u8]) -> Option<(usize, bool)> {
    let erased = *image.first()?;
    let size = [8usize, 16, 32, 64, 128].into_iter().find_map(|mb| {
        let pages = mb << 11;
        if image.len() == pages * PAGE {
            Some((mb, false))
        } else {
            (image.len() == pages * (PAGE + SPARE)).then_some((mb, true))
        }
    })?;
    (matches!(erased, 0 | 0xff) && image.iter().all(|b| *b == erased)).then_some(size)
}

/// A freshly formatted card of `megabytes`, as the console makes one.
pub fn format(megabytes: usize, with_ecc: bool) -> Result<Card, String> {
    let clusters = megabytes * 1024;
    let fat_clusters = clusters.div_ceil(256);
    let lists = fat_clusters.div_ceil(256);
    let first = 8 + lists + fat_clusters;
    let blocks = clusters / 8;
    let stride = if with_ecc { PAGE + SPARE } else { PAGE };
    let end = (blocks - 2) * 8 - first;
    let mut card = Card {
        image: vec![0xff; clusters * 2 * stride],
        stride,
        pages: 2,
        clusters,
        first,
        limit: end,
        root: 0,
        fat_at: (0..fat_clusters).map(|i| 8 + lists + i).collect(),
        fat: vec![!IN_USE; end],
        problems: Vec::new(),
    };
    let mut sb = vec![0; 1024];
    sb[..28].copy_from_slice(MAGIC);
    sb[28..35].copy_from_slice(b"1.2.0.0");
    for (o, v) in [(40, 512), (42, 2), (44, 16), (46, 0xff00)] {
        put16(&mut sb, o, v);
    }
    for (o, v) in [
        (48, clusters),
        (52, first),
        (56, end),
        (60, 0),
        (64, blocks - 1),
        (68, blocks - 2),
    ] {
        put32(&mut sb, o, v as u32);
    }
    for i in 0..32 {
        put32(
            &mut sb,
            80 + i * 4,
            if i < lists { 8 + i as u32 } else { 0 },
        );
        put32(&mut sb, 208 + i * 4, END);
    }
    sb[336] = 2;
    sb[337] = 0x2b;
    card.write_cluster(0, &sb);
    for i in 0..lists {
        let mut list = vec![0xff; 1024];
        for (j, at) in card.fat_at.iter().skip(i * 256).take(256).enumerate() {
            put32(&mut list, j * 4, *at as u32);
        }
        card.write_cluster(8 + i, &list);
    }
    card.fat[0] = END;
    let now = Time::now();
    let mut dot = Entry::folder(".", now, now);
    dot.place(2, 0, 0);
    card.write_folder(&[0], &[dot, Entry::new("..", mode::ROOT_PARENT, now, now)]);
    card.write_fat();
    Card::open(card.image)
}

// ── For the tests ────────────────────────────────────────────────────────────

#[cfg(test)]
pub fn blank(megabytes: usize, with_ecc: bool) -> Card {
    format(megabytes, with_ecc).unwrap()
}

/// An icon.sys with this title in full-width letters.
#[cfg(test)]
pub fn icon_sys(first: &str, second: &str) -> Vec<u8> {
    let wide = |text: &str| -> Vec<u8> {
        text.bytes()
            .flat_map(|b| {
                let code: u16 = match b {
                    b'0'..=b'9' => 0x824f + u16::from(b - b'0'),
                    b'A'..=b'Z' => 0x8260 + u16::from(b - b'A'),
                    b'a'..=b'z' => 0x8281 + u16::from(b - b'a'),
                    _ => 0x8140,
                };
                code.to_be_bytes()
            })
            .collect()
    };
    let mut out = vec![0; 964];
    out[..4].copy_from_slice(b"PS2D");
    let (first, second) = (wide(first), wide(second));
    put16(&mut out, 6, first.len() as u16);
    let text = [first, second].concat();
    out[192..192 + text.len()].copy_from_slice(&text);
    out
}

#[cfg(test)]
pub fn sample_save(name: &str, title: &str, files: &[(&str, usize)]) -> Save {
    let at = Time {
        year: 2005,
        month: 11,
        day: 2,
        hour: 20,
        minute: 15,
        second: 40,
    };
    let mut all = vec![SaveFile::new(
        Entry::file("icon.sys", at, at),
        icon_sys(title, ""),
    )];
    all.extend(files.iter().enumerate().map(|(n, (name, size))| {
        SaveFile::new(
            Entry::file(name, at, at),
            (0..*size).map(|i| (i * 7 + n + 1) as u8).collect(),
        )
    }));
    Save::new(Entry::folder(name, at, at), all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(card: &Card, save: &Save) -> Card {
        change(
            card,
            &Change::Add {
                save: Box::new(save.clone()),
                replace: false,
            },
        )
        .unwrap()
    }

    fn names(card: &Card) -> Vec<String> {
        card.contents().saves.iter().map(Save::name).collect()
    }

    #[test]
    fn ecc_is_the_consoles() {
        // A page of ones and one of zeros have the same code, which mymc and PCSX2 give too.
        assert_eq!(ecc(&[0xff; 128]), [0x77, 0x7f, 0x7f]);
        assert_eq!(ecc(&[0; 128]), [0x77, 0x7f, 0x7f]);
        // One bit: bit 0 of byte 0 is in the columns 0, 0 and 0, and in every line's first half.
        let mut one = [0; 128];
        one[0] = 1;
        assert_eq!(ecc(&one), [0x70, 0x00, 0x7f]);
        assert_eq!(PARITY[1], 0x87);
        assert_eq!(PARITY[0x80], 0xf0);
    }

    #[test]
    fn ecc_is_the_same_as_the_packs() {
        assert_eq!(
            PARITY[..20],
            [
                0x00, 0x87, 0x96, 0x11, 0xa5, 0x22, 0x33, 0xb4, 0xb4, 0x33, 0x22, 0xa5, 0x11, 0x96,
                0x87, 0x00, 0xc3, 0x44, 0x55, 0xd2
            ]
        );
        assert_eq!(PARITY[240..], PARITY[..16]);
        assert_eq!(ecc(&[0xff; 128]), [0x77, 0x7f, 0x7f]);
        assert_eq!(ecc(&[0; 128]), [0x77, 0x7f, 0x7f]);
        assert_eq!(spare_of(&[0; 512])[12..], [0; 4]);
    }

    #[test]
    fn a_save_takes_whole_clusters() {
        let card = blank(8, true);
        let free = card.contents().free;
        let at = Time::now();
        let file = |name, n| SaveFile::new(Entry::file(name, at, at), vec![7; n]);
        let save = Save::new(
            Entry::folder("BASCUS-97434SOCOM2", at, at),
            vec![
                file("icon.sys", 964),
                file("SOCOM2", 70_000),
                file("empty", 0),
            ],
        );
        let card = add(&card, &save);
        let c = card.contents();
        // The folder's five entries, icon.sys, the data; and the root's third entry, which takes it into a second.
        assert_eq!(c.saves[0].taken, (3 + 1 + 69) * 1024);
        assert_eq!(c.free, free - c.saves[0].taken - 1024);
        let sizes: Vec<_> = c.saves[0].files.iter().map(|f| f.size).collect();
        assert_eq!(sizes, [964, 70_000, 0]);
        // Its name is taken in any case.
        let mut again = save.clone();
        again.entry = Entry::folder("bascus-97434socom2", at, at);
        let put = |replace| Change::Add {
            save: Box::new(again.clone()),
            replace,
        };
        let e = change(&card, &put(false)).err().unwrap();
        assert!(e.contains("already"), "{e}");
        assert_eq!(
            names(&change(&card, &put(true)).unwrap()),
            ["bascus-97434socom2"]
        );
    }

    #[test]
    fn only_an_empty_card_is_unformatted() {
        assert_eq!(unformatted(&vec![0xff; 8_650_752]), Some((8, true)));
        assert_eq!(unformatted(&vec![0; 16 << 20]), Some((16, false)));
        assert_eq!(unformatted(&vec![0xff; 1000]), None);
        assert_eq!(unformatted(&[]), None);
        let mut used = vec![0xff; 8 << 20];
        used[5 << 20] = 1;
        assert_eq!(unformatted(&used), None);
        let e = Card::open(vec![0xff; 8 << 20]).err().unwrap();
        assert!(e.contains("not formatted"), "{e}");
    }

    #[test]
    fn puts_right_one_wrong_bit_and_tells_two() {
        let page: Vec<u8> = (0..512).map(|i| (i * 31) as u8).collect();
        let spare = spare_of(&page);
        for (at, bit) in [(0, 0), (127, 7), (130, 3), (511, 5)] {
            let mut wrong = page.clone();
            wrong[at] ^= 1 << bit;
            assert_eq!(check_page(&mut wrong, &spare), Checked::Corrected);
            assert_eq!(wrong, page, "bit {bit} of {at}");
        }
        let mut wrong = page.clone();
        wrong[3] ^= 1;
        wrong[90] ^= 4;
        assert_eq!(check_page(&mut wrong, &spare), Checked::Bad);
        // A wrong bit in the code itself.
        let mut bad_code = spare;
        bad_code[1] ^= 8;
        let mut same = page.clone();
        assert_eq!(check_page(&mut same, &bad_code), Checked::Corrected);
        assert_eq!(same, page);
    }

    #[test]
    fn a_blank_card_has_the_consoles_room() {
        let card = blank(8, true);
        assert_eq!(card.image().len(), 8_650_752);
        let c = card.contents();
        assert_eq!(
            c,
            Contents {
                room: 8001 * 1024,
                free: 8000 * 1024,
                ..Default::default()
            }
        );
        assert_eq!(card.capacity(), 8 << 20);
        let plain = blank(8, false);
        assert!(!plain.has_ecc());
        assert_eq!(plain.contents(), c);
    }

    #[test]
    fn saves_go_on_and_come_off_with_and_without_ecc() {
        for ecc in [true, false] {
            let empty = blank(8, ecc);
            let a = sample_save(
                "BASLUS-20001A",
                "First Game 2",
                &[("data", 3000), ("none", 0)],
            );
            let b = sample_save(
                "BESCES-50001B",
                "Second",
                &[("x", 1024), ("y", 1025), ("z", 1)],
            );
            let card = add(&add(&empty, &a), &b);
            let c = card.contents();
            assert_eq!(c.problems, Vec::<String>::new());
            assert_eq!(c.notes, Vec::<String>::new());
            assert_eq!(c.saves, [a.clone(), b.clone()]);
            assert_eq!(c.saves[0].title().as_deref(), Some("First Game 2"));
            assert_eq!(c.saves[0].entry.modified().to_string(), "2005-11-02 20:15");
            assert_eq!(c.saves[0].taken, (3 + 1 + 3) * 1024);
            // The root grew by one cluster, for its third and fourth entries.
            let used = a.clusters_needed() + b.clusters_needed() + 1;
            assert_eq!(c.free, (8000 - used) * 1024);
            let one = change(&card, &Change::Delete("BASLUS-20001A".into())).unwrap();
            assert_eq!(one.contents().saves, [b]);
            // The next save takes the deleted one's entry.
            let again = add(&one, &a);
            assert_eq!(names(&again), ["BASLUS-20001A", "BESCES-50001B"]);
            assert_eq!(again.contents().free, c.free);
            let none = change(&one, &Change::Delete("BESCES-50001B".into())).unwrap();
            assert_eq!(none.contents().free, 7999 * 1024);
        }
    }

    #[test]
    fn every_page_written_has_its_ecc() {
        let card = add(&blank(8, true), &sample_save("A", "A", &[("a", 70_000)]));
        for page in card.image().chunks(528) {
            if page[..512].iter().any(|b| *b != 0xff) {
                assert_eq!(page[512..], spare_of(&page[..512]));
            }
        }
    }

    #[test]
    fn a_folder_leads_back_to_its_entry() {
        let card = add(
            &add(&blank(8, true), &sample_save("A", "A", &[])),
            &sample_save("B", "B", &[("b", 9)]),
        );
        let (root, _) = card.root_for_change();
        assert_eq!(root[0].length(), 4);
        assert_eq!((root[3].name().as_str(), root[3].length()), ("B", 4));
        let mut walk = Walk {
            seen: vec![false; card.fat.len()],
            ..Walk::default()
        };
        let (b, _) = card.read_folder(root[3].cluster(), 4, "", &mut walk);
        assert_eq!((b[0].name().as_str(), b[0].cluster()), (".", card.root));
        assert_eq!(u32_at(b[0].raw(), 20), 3);
    }

    #[test]
    fn large_cards_have_more_of_everything() {
        // 64 MB: 256 parts of the FAT; one more list would start at 128 MB.
        let big = sample_save("BIG", "Big", &[("big", 9_000_000)]);
        for size in [64, 128] {
            let card = add(&blank(size, true), &big);
            assert_eq!(card.contents().saves, std::slice::from_ref(&big));
        }
    }

    #[test]
    fn what_does_not_fit_or_is_there_already_is_refused() {
        let card = add(&blank(8, true), &sample_save("A", "A", &[("a", 10)]));
        let put = |save: Save, replace| {
            change(
                &card,
                &Change::Add {
                    save: Box::new(save),
                    replace,
                },
            )
        };
        let e = put(sample_save("B", "B", &[("b", 8 << 20)]), false)
            .err()
            .unwrap();
        assert!(e.contains("KB free"), "{e}");
        let e = put(sample_save("A", "A", &[]), false).err().unwrap();
        assert!(e.contains("already"), "{e}");
        let new = sample_save("A", "New", &[("other", 5000)]);
        assert_eq!(put(new.clone(), true).unwrap().contents().saves, [new]);
        assert!(change(&card, &Change::Delete("a".into())).is_err());
        let twice = sample_save("C", "C", &[("x", 1), ("x", 2)]);
        assert!(put(twice, false).err().unwrap().contains("two files"));
        // To the last cluster, and not one more. The root grows by one.
        let left = 8000 - sample_save("A", "A", &[("a", 10)]).clusters_needed() - 1 - 3;
        assert_eq!(
            put(sample_save("F", "F", &[("f", left * 1024)]), false)
                .unwrap()
                .contents()
                .free,
            0
        );
        assert!(put(sample_save("F", "F", &[("f", left * 1024 + 1)]), false).is_err());
    }

    /// Changes a FAT entry behind the card's back.
    fn with_fat(card: &Card, at: usize, value: u32) -> Card {
        let mut c = card.clone();
        c.fat[at] = value;
        c.write_fat();
        Card::open(c.image).unwrap()
    }

    #[test]
    fn damaged_cards_read_as_far_as_they_go_and_are_not_written() {
        let a = sample_save("A", "A", &[("a", 5000)]);
        let b = sample_save("B", "B", &[("b", 3000)]);
        let card = add(&add(&blank(8, true), &a), &b);
        let c = card.contents();
        let file = c.saves[0].files[1].entry.cluster();
        let other = c.saves[1].files[1].entry.cluster();
        let refused = |card: &Card, why: &str, reads: usize| {
            let c = card.contents();
            assert!(
                c.problems.iter().any(|p| p.contains(why)),
                "{:?}",
                c.problems
            );
            assert_eq!(c.saves.len(), 2);
            assert_eq!(c.saves[1], b);
            assert_eq!(c.saves[0].files[1].data.len(), reads);
            assert_eq!(c.saves[0].files[1].size, 5000);
            let e = change(card, &Change::Delete("B".into())).err().unwrap();
            assert!(e.contains("damaged"), "{e}");
        };
        refused(
            &with_fat(&card, file as usize, END),
            "before its size",
            1024,
        );
        refused(
            &with_fat(&card, file as usize, IN_USE | file),
            "already taken",
            1024,
        );
        refused(
            &with_fat(&card, file as usize, IN_USE | 9000),
            "past the end",
            1024,
        );
        refused(&with_fat(&card, file as usize + 1, 7), "marked free", 1024);
        // Two files on the same clusters: the second to be read is the one cut.
        let shared = with_fat(&card, other as usize, IN_USE | file).contents();
        assert!(shared.problems.iter().any(|p| p.contains("already taken")));
        // A page with more wrong bits than can be put right.
        let mut image = card.image().to_vec();
        let at = (card.first + file as usize) * 2 * 528;
        image[at] ^= 1;
        image[at + 77] ^= 2;
        refused(&Card::open(image).unwrap(), "ECC", 5000);
    }

    #[test]
    fn a_single_wrong_bit_is_only_noted() {
        let a = sample_save("A", "A", &[("a", 5000)]);
        let card = add(&blank(8, true), &a);
        let mut image = card.image().to_vec();
        let file = card.contents().saves[0].files[1].entry.cluster() as usize;
        image[(card.first + file) * 2 * 528 + 9] ^= 0x10;
        let c = Card::open(image).unwrap().contents();
        assert_eq!(
            (c.saves.as_slice(), c.problems.len(), c.notes.len()),
            ([a].as_slice(), 0, 1)
        );
    }

    #[test]
    fn cut_and_scrambled_files_do_not_break_it() {
        let card = add(&blank(1, true), &sample_save("A", "A", &[("a", 50_000)]));
        let whole = card.image();
        for length in [
            512,
            600,
            5280,
            20_000,
            60_000,
            whole.len() / 2,
            whole.len() - 1,
        ] {
            if let Ok(c) = Card::open(whole[..length].to_vec()) {
                assert!(!c.contents().problems.is_empty(), "{length}");
            }
        }
        // Every word of the superblock, the FAT's start and the root, set to numbers that lead astray.
        for at in (28..340)
            .step_by(4)
            .chain((8 * 1056..8 * 1056 + 16).step_by(4))
            .chain((card.first * 1056..card.first * 1056 + 1600).step_by(4))
        {
            for value in [0, 1, 0x7fff_ffff, 0x8000_0000, END] {
                let mut image = whole.to_vec();
                put32(&mut image, at, value);
                // As a program that keeps no ECC, so that the value is taken as it is.
                let page = at / 528 * 528;
                image[page + 512..page + 528].fill(0);
                if let Ok(c) = Card::open(image) {
                    let _ = c.contents();
                    let _ = change(&c, &Change::Delete("A".into()));
                }
            }
        }
    }

    #[test]
    fn says_what_a_file_is_instead() {
        let e = |b: Vec<u8>| Card::open(b).err().unwrap();
        assert!(e(vec![0xff; 8_650_752]).contains("not formatted"));
        let mut ps1 = vec![0; 128 * 1024];
        ps1[..2].copy_from_slice(b"MC");
        assert!(e(ps1).contains("PS1"));
        assert!(e(vec![1; 4096]).contains("not a PS2 memory card"));
        assert!(e(Vec::new()).contains("too short"));
    }

    #[test]
    fn a_write_the_console_did_not_finish_is_left_to_it() {
        let card = blank(8, true);
        let mut image = card.image().to_vec();
        let at = 1022 * 16 * 528;
        put32(&mut image, at, 12);
        put32(&mut image, at + 4, 12);
        let c = Card::open(image).unwrap().contents();
        assert!(c.problems[0].contains("interrupted"), "{:?}", c.problems);
    }

    #[test]
    fn folders_in_a_save_are_shown_and_deleted_with_it() {
        let mut card = add(&blank(8, true), &sample_save("A", "A", &[("a", 2000)]));
        let free = blank(8, true).contents().free;
        // Turn the file "a" into a folder with one file, by hand.
        let (root, _) = card.root_for_change();
        let folder = root[2].cluster();
        let mut walk = Walk {
            seen: vec![false; card.fat.len()],
            ..Walk::default()
        };
        let (mut entries, chain) = card.read_folder(folder, 4, "", &mut walk);
        let old = entries[3].cluster();
        let at = entries[3].created();
        let mut sub = Entry::folder("SUB", at, at);
        sub.place(3, old, 0);
        let inner = card.allocate(1).unwrap();
        card.write_data(&inner, b"hello");
        let mut file = Entry::file("in", at, at);
        file.place(5, inner[0], 0);
        let sub_chain = [old, card.fat[old as usize] & !IN_USE];
        card.write_folder(
            &sub_chain,
            &[
                Entry::folder(".", at, at),
                Entry::folder("..", at, at),
                file,
            ],
        );
        entries[3] = sub;
        card.write_folder(&chain, &entries);
        card.write_fat();
        let card = Card::open(card.image).unwrap();
        let c = card.contents();
        assert_eq!(c.problems, Vec::<String>::new());
        assert_eq!(c.saves[0].folders, 1);
        assert_eq!(c.saves[0].files[1].name, "SUB/in");
        assert_eq!(c.saves[0].files[1].data, b"hello");
        assert!(
            write_psu(&c.saves[0])
                .unwrap_err()
                .contains("folders inside")
        );
        let gone = change(&card, &Change::Delete("A".into()))
            .unwrap()
            .contents();
        // Only the cluster the root grew by stays.
        assert_eq!(gone.free, free - 1024);
        assert_eq!(gone.notes, Vec::<String>::new());
    }

    #[test]
    fn psu_files_round_trip() {
        let save = sample_save(
            "BASLUS-20001A",
            "Game",
            &[("a", 1024), ("b", 500), ("c", 0), ("d", 1500)],
        );
        let psu = write_psu(&save).unwrap();
        // Three entries, then each file's entry and its data filled up to 1 KB.
        assert_eq!(psu.len(), 512 * 3 + (512 + 1024) * 3 + 512 + 512 + 2048);
        assert_eq!(read_psu(&psu).unwrap(), save);
        let card = add(&blank(8, true), &read_psu(&psu).unwrap());
        assert_eq!(write_psu(&card.contents().saves[0]).unwrap(), psu);
        assert!(read_psu(&psu[..psu.len() - 1500]).is_err());
        assert!(read_psu(&psu[512..]).is_err());
        assert!(read_psu(b"PK\x03\x04").is_err());
        let mut long = psu;
        put32(&mut long, 1536 + 4, u32::MAX);
        assert!(read_psu(&long).is_err());
    }

    #[test]
    fn titles_read_in_letters_and_in_japanese() {
        assert_eq!(
            icon_title(&icon_sys("GAME 2", "Profile")).as_deref(),
            Some("GAME 2 Profile")
        );
        assert_eq!(icon_title(b"PS2X"), None);
        assert_eq!(icon_title(&icon_sys("", "")), None);
        // ゲーム, ｶﾅ and "A-B!" in full width.
        assert_eq!(
            decode_shift_jis(b"\x83\x51\x81\x5b\x83\x80 \xb6\xc5"),
            "ゲーム ｶﾅ"
        );
        assert_eq!(
            decode_shift_jis(b"\x82\x60\x81\x7c\x82\x61\x81\x49\0\x82\x60"),
            "A-B!"
        );
        #[cfg(windows)]
        assert_eq!(decode_shift_jis(b"\x93\xfa\x96\x7b"), "日本");
        // Half a letter at the end.
        assert_eq!(decode_shift_jis(b"A\x82"), "A");
    }

    #[test]
    fn times_show_where_the_user_is() {
        assert_eq!(Time::default().local(), Time::default());
        let japan = Time::from_seconds(1_131_000_000);
        let away = japan.to_seconds() - 9 * 3600 - japan.local().to_seconds();
        assert!(away.abs() <= 14 * 3600 && away % 900 == 0, "{away}");
    }

    #[test]
    fn times_convert_both_ways() {
        let t = Time {
            year: 2017,
            month: 8,
            day: 12,
            hour: 21,
            minute: 15,
            second: 30,
        };
        assert_eq!(t.to_seconds(), 1_502_572_530);
        assert_eq!(Time::from_seconds(1_502_572_530), t);
        assert_eq!(Time::default().to_string(), "no date");
        let mut b = [0; 8];
        t.write(&mut b);
        assert_eq!(Time::read(&b), t);
    }
}
