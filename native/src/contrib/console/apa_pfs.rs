//! PS2 hard disk images, read only, for the HDD browser: the partition table (APA), the files in front of an installed
//! game (its attribute area) and the file system inside a partition (PFS). Images are many gigabytes: only what is
//! asked for is read.
//!
//! APA counts in sectors of 512 bytes. A partition starts with a 1 KB header: its checksum, "APA", the next header's
//! sector, its name, start, length, type and flags, when it was made, and its sub-partitions' starts and lengths. The
//! first header is in sector 0, and the last one's next is 0. A partition grows by sub-partitions elsewhere on the
//! disk, which have headers of their own (with a flag) in the same row.
//!
//! The attribute area is 4 KB into a partition: "PS2ICON3D", then offset and size of each file, from the area's start.
//!
//! PFS's superblock is 4 MB into the partition. A place is a zone's number (zones are 2 to 128 KB) in the partition
//! or one of its sub-partitions, and how many zones follow on. An inode is 1 KB: the first of its places is itself,
//! the next 113 are its content, and further inodes (123 places each, the first again itself) follow by `next`. A
//! folder's content is rows of 512 bytes filled with entries: inode, name length, the entry's own length, name.
//!
//! The layout follows Code Designer's `Ps2HddImage.cs`, Ps2Emulator's `hddfs.rs` and the PS2SDK's libapa and libpfs.

use std::{
    collections::HashSet,
    fs, io,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use super::{memory_card::Time, memory_card_files::host_name};

pub const SECTOR: u64 = 512;
const APA_MAGIC: u32 = 0x0041_5041;
const PFS_MAGIC: u32 = 0x5046_5300;
const JOURNAL_MAGIC: u32 = 0x5046_534c;
const INODE_MAGIC: u32 = 0x5345_4744;
const MORE_MAGIC: u32 = 0x5345_4749;
const SUPERBLOCK: u64 = 8192 * SECTOR;
const ATTRIBUTES: u64 = 0x1000;
/// The attribute area ends where the superblock starts.
const ATTRIBUTES_SIZE: u64 = SUPERBLOCK - ATTRIBUTES;
const INODE: usize = 1024;
const PLACES: usize = 114;
const MORE_PLACES: usize = 123;
const MAX_PARTITIONS: usize = 8192;
/// A folder with more bytes of entries than this is damaged.
const MAX_FOLDER: u64 = 64 << 20;
const CHUNK: usize = 1 << 20;
const DEPTH: usize = 64;

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// The sum both headers and inodes keep of themselves: every word but the first.
fn checksum(b: &[u8]) -> u32 {
    (1..256).fold(0, |sum, i| u32::wrapping_add(sum, u32_at(b, i * 4)))
}

fn text(b: &[u8]) -> String {
    b.iter()
        .take_while(|c| **c != 0)
        .map(|c| char::from(*c))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Partition {
    pub name: String,
    pub kind: u16,
    pub created: Time,
    /// Start and length in sectors: its own, then its sub-partitions'.
    pub parts: Vec<(u64, u64)>,
}

impl Partition {
    pub fn size(&self) -> u64 {
        self.parts.iter().map(|p| p.1 * SECTOR).sum()
    }

    pub fn kind_name(&self) -> String {
        match self.kind {
            0x0001 => "Boot area".into(),
            0x0082 => "Linux swap".into(),
            0x0083 => "Linux".into(),
            0x0088 => "Linux (ReiserFS)".into(),
            0x0100 => "PFS".into(),
            0x0101 => "CFS".into(),
            0x1337 => "HDLoader game".into(),
            other => format!("Type {other:04X}"),
        }
    }

    /// Why its content is not shown, for the kinds Studio does not read.
    pub fn unsupported(&self) -> Option<&'static str> {
        match self.kind {
            0x0001 => Some("The disk's boot area holds no files."),
            0x0100 => None,
            0x1337 => Some("An HDLoader game is a whole disc, not files: Studio does not read it."),
            0x0101 => Some("Studio does not read CFS, only PFS."),
            0x0082 | 0x0083 | 0x0088 => Some("Studio does not read Linux partitions."),
            _ => Some("Studio does not know this kind of partition."),
        }
    }
}

/// Zones on the disk: their number in part `part` of the partition, and how many follow on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Place {
    zone: u32,
    part: u16,
    count: u16,
}

impl Place {
    fn read(b: &[u8], o: usize) -> Self {
        Self {
            zone: u32_at(b, o),
            part: u16_at(b, o + 4),
            count: u16_at(b, o + 6),
        }
    }
}

/// A partition's file system.
#[derive(Clone, Copy, Debug)]
pub struct Pfs {
    zone: u64,
    root: Place,
    /// The console stopped while it wrote here: its newest changes may only be in the file system's journal.
    pub unclean: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Folder,
    File,
    /// A link, a device: listed, and nothing to copy.
    Other,
}

/// Where an item's content is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    /// A file of the attribute area: its offset in the partition.
    Attributes(u64),
    Inode(Place),
}

/// A file or folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: Time,
    /// What is wrong with it.
    pub problem: Option<String>,
    source: Source,
}

struct Inode {
    raw: Vec<u8>,
}

impl Inode {
    fn kind(&self) -> Kind {
        match u16_at(&self.raw, 0x3b8) & 0xf000 {
            0x1000 => Kind::Folder,
            0x2000 => Kind::File,
            _ => Kind::Other,
        }
    }

    fn size(&self) -> u64 {
        u64::from(u32_at(&self.raw, 0x3d8)) | u64::from(u32_at(&self.raw, 0x3dc)) << 32
    }

    /// Places in it and the inodes that follow it, theirs included.
    fn places(&self) -> usize {
        u32_at(&self.raw, 0x3e4) as usize
    }

    fn place(&self, i: usize) -> Place {
        Place::read(&self.raw, 0x28 + i * 8)
    }

    fn next(&self) -> Place {
        Place::read(&self.raw, 0x10)
    }
}

/// An open image.
pub struct Disk<R> {
    from: R,
    pub size: u64,
}

/// What the partition table says.
#[derive(Clone, Debug, Default)]
pub struct Table {
    pub partitions: Vec<Partition>,
    pub problems: Vec<String>,
}

impl Disk<fs::File> {
    /// Opens an image for reading only.
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = fs::File::open(path)
            .map_err(|e| format!("{} cannot be opened: {e}", path.display()))?;
        Self::new(file)
    }
}

impl<R: Read + Seek> Disk<R> {
    pub fn new(mut from: R) -> Result<Self, String> {
        let size = from
            .seek(SeekFrom::End(0))
            .map_err(|e| format!("The image cannot be read: {e}"))?;
        Ok(Self { from, size })
    }

    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), String> {
        if at
            .checked_add(to.len() as u64)
            .is_none_or(|end| end > self.size)
        {
            return Err("It lies past the end of the image.".into());
        }
        self.from
            .seek(SeekFrom::Start(at))
            .and_then(|_| self.from.read_exact(to))
            .map_err(|e| format!("The image cannot be read: {e}"))
    }

    fn read_vec(&mut self, at: u64, length: usize) -> Result<Vec<u8>, String> {
        let mut out = vec![0; length];
        self.read(at, &mut out)?;
        Ok(out)
    }

    pub fn table(&mut self) -> Result<Table, String> {
        const NOT: &str = "This is not a PS2 hard disk image: it has no APA partition table.";
        let mut header = self.read_vec(0, 1024).map_err(|_| NOT.to_owned())?;
        if header.starts_with(b"MComprHD") {
            return Err("This is a compressed image (CHD), which Studio does not read. Unpack it to a raw image first.".into());
        }
        if u32_at(&header, 4) != APA_MAGIC {
            return Err(NOT.into());
        }
        let mut out = Table::default();
        let mut seen = HashSet::new();
        let mut sector = 0u64;
        loop {
            seen.insert(sector);
            let name = text(&header[0x10..0x30]);
            if u32_at(&header, 0) != checksum(&header) {
                out.problems.push(format!(
                    "The header of {} fails its check, so what it says may be wrong.",
                    if name.is_empty() {
                        "a free area"
                    } else {
                        &name
                    }
                ));
            }
            let (kind, flags) = (u16_at(&header, 0x48), u16_at(&header, 0x4a));
            // Free space has no type; a sub-partition is listed with the partition it belongs to. The first header is
            // the disk's own.
            if sector != 0 && kind != 0 && flags & 1 == 0 {
                let subs = (u32_at(&header, 0x4c) as usize).min(64);
                let mut parts = vec![(sector, u64::from(u32_at(&header, 0x44)))];
                parts.extend((0..subs).map(|i| {
                    let at = 0x200 + i * 8;
                    (
                        u64::from(u32_at(&header, at)),
                        u64::from(u32_at(&header, at + 4)),
                    )
                }));
                if parts.iter().any(|p| (p.0 + p.1) * SECTOR > self.size) {
                    out.problems.push(format!(
                        "{name} goes on past the end of the image, which is cut short."
                    ));
                }
                out.partitions.push(Partition {
                    name,
                    kind,
                    created: Time::read(&header[0x50..0x58]),
                    parts,
                });
            }
            sector = u64::from(u32_at(&header, 8));
            if sector == 0 {
                break;
            }
            let cut = if seen.contains(&sector) || seen.len() == MAX_PARTITIONS {
                Some("runs in a circle")
            } else if self.read(sector * SECTOR, &mut header).is_err() {
                Some("goes on past the end of the image")
            } else if u32_at(&header, 4) != APA_MAGIC {
                Some("is broken")
            } else {
                None
            };
            if let Some(cut) = cut {
                out.problems.push(format!(
                    "The partition table {cut} after {}, so some may be missing.",
                    if seen.len() == 1 {
                        "its first entry".into()
                    } else {
                        format!("{} entries", seen.len())
                    }
                ));
                break;
            }
        }
        Ok(out)
    }

    /// The files of a partition's attribute area; none when it has no area.
    pub fn attributes(&mut self, p: &Partition) -> Result<Vec<Item>, String> {
        const NAMES: [&str; 6] = [
            "system.cnf",
            "icon.sys",
            "list.ico",
            "del.ico",
            "boot.kelf",
            "boot.kirx",
        ];
        let base = p.parts[0].0 * SECTOR + ATTRIBUTES;
        let area = self.read_vec(base, 512)?;
        if !area.starts_with(b"PS2ICON3D") {
            return Ok(Vec::new());
        }
        Ok((0..62)
            .filter_map(|i| {
                let (at, size) = (
                    u64::from(u32_at(&area, 0x10 + i * 8)),
                    u64::from(u32_at(&area, 0x14 + i * 8)),
                );
                (at != 0 && size != 0).then(|| Item {
                    name: NAMES
                        .get(i)
                        .map_or_else(|| format!("header_{i}"), |n| (*n).to_owned()),
                    kind: Kind::File,
                    size,
                    modified: p.created,
                    problem: (at + size > ATTRIBUTES_SIZE)
                        .then(|| "Its size is more than the area holds.".into()),
                    source: Source::Attributes(ATTRIBUTES + at),
                })
            })
            .collect())
    }

    pub fn pfs(&mut self, p: &Partition) -> Result<Pfs, String> {
        let sb = self
            .read_vec(p.parts[0].0 * SECTOR + SUPERBLOCK, 512)
            .map_err(|_| "The image ends before this partition's file system.".to_owned())?;
        if u32_at(&sb, 0) != PFS_MAGIC {
            return Err("This partition is not formatted: it has no PFS file system.".into());
        }
        let zone = u64::from(u32_at(&sb, 16));
        if !zone.is_power_of_two() || !(2048..=128 << 10).contains(&zone) {
            return Err(format!(
                "This partition's PFS has zones of {zone} bytes, which Studio does not read."
            ));
        }
        let mut out = Pfs {
            zone,
            root: Place::read(&sb, 32),
            unclean: false,
        };
        // The journal counts the writes it still has to make in the file system.
        if let Ok(at) = self.locate(p, &out, Place::read(&sb, 24))
            && let Ok(journal) = self.read_vec(at, 512)
        {
            out.unclean = u32_at(&journal, 0) == JOURNAL_MAGIC && u16_at(&journal, 4) != 0;
        }
        Ok(out)
    }

    /// Where a place starts on the disk, once all of it is inside its part of the partition.
    fn locate(&self, p: &Partition, fs: &Pfs, place: Place) -> Result<u64, String> {
        let (start, length) = *p.parts.get(usize::from(place.part)).ok_or_else(|| {
            format!(
                "Part of it is in sub-partition {}, which {} does not have.",
                place.part, p.name
            )
        })?;
        let at = u64::from(place.zone) * fs.zone;
        if at + u64::from(place.count) * fs.zone > length * SECTOR {
            return Err("It points past the end of its partition.".into());
        }
        Ok(start * SECTOR + at)
    }

    fn inode(
        &mut self,
        p: &Partition,
        fs: &Pfs,
        place: Place,
        magic: u32,
    ) -> Result<Inode, String> {
        let at = self.locate(p, fs, place)?;
        let raw = self.read_vec(at, INODE)?;
        if u32_at(&raw, 4) != magic {
            return Err("Its inode is damaged.".into());
        }
        Ok(Inode { raw })
    }

    /// Hands an inode's content to `each` a piece at a time.
    fn content(
        &mut self,
        p: &Partition,
        fs: &Pfs,
        inode: Inode,
        each: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let (mut left, total) = (inode.size(), inode.places());
        let mut buffer = vec![0; CHUNK.min(left.max(1) as usize)];
        let mut segment = inode;
        let mut seen = HashSet::new();
        let mut i = 1;
        while left > 0 {
            if i >= total {
                return Err("It ends before its size says.".into());
            }
            let local = if i < PLACES {
                i
            } else {
                (i - PLACES) % MORE_PLACES
            };
            if i >= PLACES && local == 0 {
                let next = segment.next();
                if !seen.insert(next) {
                    return Err("Its inodes run in a circle.".into());
                }
                segment = self.inode(p, fs, next, MORE_MAGIC)?;
                i += 1;
                continue;
            }
            let place = segment.place(local);
            if place.count == 0 {
                return Err("Part of it is missing.".into());
            }
            let mut at = self.locate(p, fs, place)?;
            let mut here = (u64::from(place.count) * fs.zone).min(left);
            left -= here;
            while here > 0 {
                let n = here.min(buffer.len() as u64) as usize;
                self.read(at, &mut buffer[..n])?;
                each(&buffer[..n])?;
                at += n as u64;
                here -= n as u64;
            }
            i += 1;
        }
        Ok(())
    }

    /// The partition's top folder.
    pub fn root(&mut self, p: &Partition, fs: &Pfs) -> Result<Vec<Item>, String> {
        self.folder(p, fs, fs.root)
    }

    /// What a folder holds: folders first, then by name.
    pub fn list(&mut self, p: &Partition, fs: &Pfs, folder: &Item) -> Result<Vec<Item>, String> {
        match folder.source {
            Source::Inode(at) if folder.kind == Kind::Folder => self.folder(p, fs, at),
            _ => Err(format!("{} is not a folder.", folder.name)),
        }
    }

    fn folder(&mut self, p: &Partition, fs: &Pfs, at: Place) -> Result<Vec<Item>, String> {
        let inode = self.inode(p, fs, at, INODE_MAGIC)?;
        if inode.kind() != Kind::Folder {
            return Err("It is not a folder.".into());
        }
        if inode.size() > MAX_FOLDER {
            return Err("Its inode is damaged.".into());
        }
        let mut raw = Vec::new();
        self.content(p, fs, inode, &mut |piece| {
            raw.extend_from_slice(piece);
            Ok(())
        })?;
        let mut out = Vec::new();
        for row in raw.as_chunks::<512>().0 {
            let mut o = 0;
            while o + 8 <= row.len() {
                // The top four bits are the entry's kind.
                let length = usize::from(u16_at(row, o + 6) & 0xfff);
                let name = usize::from(row[o + 5]);
                if length < 8 || length % 4 != 0 || o + length > row.len() || 8 + name > length {
                    break;
                }
                let place = Place {
                    zone: u32_at(row, o),
                    part: u16::from(row[o + 4]),
                    count: 1,
                };
                let name = text(&row[o + 8..o + 8 + name]);
                o += length;
                // The first entry of a row stays when it is deleted, without a name.
                if name.is_empty() || name == "." || name == ".." {
                    continue;
                }
                out.push(self.item(p, fs, name, place));
            }
        }
        out.sort_by(|a, b| {
            (a.kind != Kind::Folder, a.name.to_lowercase())
                .cmp(&(b.kind != Kind::Folder, b.name.to_lowercase()))
        });
        Ok(out)
    }

    fn item(&mut self, p: &Partition, fs: &Pfs, name: String, place: Place) -> Item {
        let (kind, size, modified, problem) = match self.inode(p, fs, place, INODE_MAGIC) {
            Ok(i) => (
                i.kind(),
                if i.kind() == Kind::File { i.size() } else { 0 },
                Time::read(&i.raw[0x3d0..0x3d8]),
                (u32_at(&i.raw, 0) != checksum(&i.raw))
                    .then(|| "Its inode fails its check, so it may not be whole.".into()),
            ),
            Err(e) => (Kind::Other, 0, Time::default(), Some(e)),
        };
        Item {
            name,
            kind,
            size,
            modified,
            problem,
            source: Source::Inode(place),
        }
    }

    /// Hands a file's content to `each`.
    pub fn file(
        &mut self,
        p: &Partition,
        fs: Option<&Pfs>,
        file: &Item,
        each: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        match (file.source, fs) {
            (Source::Attributes(at), _) => {
                if at + file.size > SUPERBLOCK {
                    return Err("Its size is more than the area holds.".into());
                }
                each(&self.read_vec(p.parts[0].0 * SECTOR + at, file.size as usize)?)
            }
            (Source::Inode(at), Some(fs)) => {
                let inode = self.inode(p, fs, at, INODE_MAGIC)?;
                self.content(p, fs, inode, each)
            }
            _ => Err("This partition has no file system.".into()),
        }
    }
}

// ── Copying out ──────────────────────────────────────────────────────────────

/// How far a copy is, shared with the page that shows it and can stop it.
#[derive(Default)]
pub struct Progress {
    pub stop: AtomicBool,
    pub bytes: AtomicU64,
    pub files: AtomicU64,
    pub now: Mutex<String>,
}

/// What to copy out of a partition.
#[derive(Clone, Debug)]
pub enum What {
    /// Everything: the attribute area's files (in a folder `_header`), then the file system's.
    Partition,
    One(Item),
}

#[derive(Debug, Default, PartialEq)]
pub struct Copied {
    /// The file or folder made.
    pub path: PathBuf,
    pub files: usize,
    pub bytes: u64,
    /// What was left out, and why.
    pub skipped: Vec<String>,
    pub stopped: bool,
}

/// Why a copy ends early.
enum Halt {
    Stopped,
    /// This machine's disk: full, or not writable.
    Host(String),
}

struct Copier<'a, R> {
    disk: Disk<R>,
    partition: &'a Partition,
    pfs: Option<Pfs>,
    progress: &'a Progress,
    out: Copied,
}

/// Copies `what` into `folder`, under its own name, or that name with a number where it is taken: nothing there is
/// written over. What does not read is left out and named; a file that stops halfway is removed.
pub fn copy_out<R: Read + Seek>(
    disk: Disk<R>,
    partition: &Partition,
    what: &What,
    folder: &Path,
    progress: &Progress,
) -> Result<Copied, String> {
    let mut copy = Copier {
        disk,
        partition,
        pfs: None,
        progress,
        out: Copied::default(),
    };
    if partition.unsupported().is_none() {
        match copy.disk.pfs(partition) {
            Ok(fs) => copy.pfs = Some(fs),
            Err(e) => copy.out.skipped.push(format!("{}: {e}", partition.name)),
        }
    }
    let result = match what {
        What::One(item) if item.kind == Kind::Folder => copy.folder(item, folder, &mut Vec::new()),
        What::One(item) => copy.file(item, folder).map(|p| {
            copy.out.path = p.unwrap_or_default();
        }),
        What::Partition => copy.all(folder),
    };
    match result {
        Ok(()) => {}
        Err(Halt::Stopped) => copy.out.stopped = true,
        Err(Halt::Host(e)) => return Err(e),
    }
    Ok(copy.out)
}

/// `name` in `folder`, or "name (2)" and so on; `make` fails with AlreadyExists while a name is taken.
fn make_new<T>(
    folder: &Path,
    name: &str,
    extension: bool,
    make: impl Fn(&Path) -> io::Result<T>,
) -> Result<(PathBuf, T), Halt> {
    let name = host_name(name);
    let (stem, extension) = match name.rsplit_once('.') {
        Some((s, e)) if extension && !s.is_empty() => (s.to_owned(), format!(".{e}")),
        _ => (name.clone(), String::new()),
    };
    let mut n = 1;
    loop {
        let path = folder.join(if n == 1 {
            name.clone()
        } else {
            format!("{stem} ({n}){extension}")
        });
        match make(&path) {
            Ok(t) => return Ok((path, t)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 10_000 => n += 1,
            Err(e) => {
                return Err(Halt::Host(format!(
                    "{} cannot be made: {e}",
                    path.display()
                )));
            }
        }
    }
}

impl<R: Read + Seek> Copier<'_, R> {
    fn skip(&mut self, name: &str, why: &str) {
        self.out.skipped.push(format!("{name}: {why}"));
    }

    fn all(&mut self, folder: &Path) -> Result<(), Halt> {
        let p = self.partition;
        let (path, ()) = make_new(folder, &p.name, false, |p| fs::create_dir(p))?;
        self.out.path = path.clone();
        match self.disk.attributes(p) {
            Ok(files) if !files.is_empty() => {
                let (path, ()) = make_new(&path, "_header", false, |p| fs::create_dir(p))?;
                for f in files {
                    self.file(&f, &path)?;
                }
            }
            Ok(_) => {}
            Err(e) => self.skip("_header", &e),
        }
        let Some(fs) = self.pfs else {
            return Ok(());
        };
        match self.disk.root(p, &fs) {
            Ok(items) => self.items(items, &path, &mut vec![fs.root]),
            Err(e) => {
                self.skip(&p.name, &e);
                Ok(())
            }
        }
    }

    fn items(&mut self, items: Vec<Item>, to: &Path, above: &mut Vec<Place>) -> Result<(), Halt> {
        for item in items {
            match item.kind {
                Kind::Folder => {
                    let made = std::mem::take(&mut self.out.path);
                    self.folder(&item, to, above)?;
                    self.out.path = made;
                }
                Kind::File => {
                    self.file(&item, to)?;
                }
                Kind::Other => {
                    let why = item
                        .problem
                        .clone()
                        .unwrap_or_else(|| "it is a link or a device".into());
                    self.skip(&item.name, &why);
                }
            }
        }
        Ok(())
    }

    fn folder(&mut self, item: &Item, to: &Path, above: &mut Vec<Place>) -> Result<(), Halt> {
        self.go_on()?;
        let (Source::Inode(at), Some(fs)) = (item.source, self.pfs) else {
            self.skip(&item.name, "it is not in a file system");
            return Ok(());
        };
        if above.contains(&at) || above.len() == DEPTH {
            self.skip(&item.name, "the folder is inside itself");
            return Ok(());
        }
        let (path, ()) = make_new(to, &item.name, false, |p| fs::create_dir(p))?;
        self.out.path = path.clone();
        match self.disk.list(self.partition, &fs, item) {
            Ok(items) => {
                above.push(at);
                let done = self.items(items, &path, above);
                above.pop();
                self.out.path = path;
                done
            }
            Err(e) => {
                self.skip(&item.name, &e);
                Ok(())
            }
        }
    }

    fn go_on(&self) -> Result<(), Halt> {
        if self.progress.stop.load(Ordering::Relaxed) {
            return Err(Halt::Stopped);
        }
        Ok(())
    }

    /// The file made, or None when it was left out.
    fn file(&mut self, item: &Item, to: &Path) -> Result<Option<PathBuf>, Halt> {
        self.go_on()?;
        if let Ok(mut now) = self.progress.now.lock() {
            now.clone_from(&item.name);
        }
        let (path, mut file) = make_new(to, &item.name, true, |p| fs::File::create_new(p))?;
        let mut halt = None;
        let mut done = 0;
        let progress = self.progress;
        let read = self
            .disk
            .file(self.partition, self.pfs.as_ref(), item, &mut |piece| {
                if progress.stop.load(Ordering::Relaxed) {
                    halt = Some(Halt::Stopped);
                } else if let Err(e) = file.write_all(piece) {
                    halt = Some(Halt::Host(format!("{} cannot be written: {e}", item.name)));
                }
                done += piece.len() as u64;
                progress
                    .bytes
                    .fetch_add(piece.len() as u64, Ordering::Relaxed);
                if halt.is_some() {
                    Err(String::new())
                } else {
                    Ok(())
                }
            });
        drop(file);
        let Err(why) = read else {
            self.out.files += 1;
            self.out.bytes += done;
            self.progress.files.fetch_add(1, Ordering::Relaxed);
            if let Some(p) = &item.problem {
                self.out
                    .skipped
                    .push(format!("{} was copied, but: {p}", item.name));
            }
            return Ok(Some(path));
        };
        let _ = fs::remove_file(&path);
        match halt {
            Some(halt) => Err(halt),
            None => {
                self.skip(&item.name, &why);
                Ok(None)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const ZONE: usize = 8192;
    /// The test disk: a first header, PP.TEST at 128 KB with room for its file system, its sub-partition after it.
    const MAIN: usize = 256;
    const MAIN_LENGTH: usize = 16_384;
    const SUB: usize = MAIN + MAIN_LENGTH;
    const SUB_LENGTH: usize = 4096;
    /// The first zone after the superblock's.
    const Z: u32 = 520;

    fn put(b: &mut [u8], at: usize, bytes: &[u8]) {
        b[at..at + bytes.len()].copy_from_slice(bytes);
    }

    fn put32(b: &mut [u8], at: usize, v: u32) {
        put(b, at, &v.to_le_bytes());
    }

    const WHEN: Time = Time {
        year: 2006,
        month: 5,
        day: 4,
        hour: 3,
        minute: 2,
        second: 1,
    };

    fn sum(b: &mut [u8]) {
        let c = checksum(b);
        put32(b, 0, c);
    }

    fn header(
        name: &str,
        sector: usize,
        length: usize,
        kind: u16,
        flags: u16,
        next: usize,
    ) -> Vec<u8> {
        let mut b = vec![0; 1024];
        put32(&mut b, 4, APA_MAGIC);
        put32(&mut b, 8, next as u32);
        put(&mut b, 0x10, name.as_bytes());
        put32(&mut b, 0x40, sector as u32);
        put32(&mut b, 0x44, length as u32);
        put(&mut b, 0x48, &kind.to_le_bytes());
        put(&mut b, 0x4a, &flags.to_le_bytes());
        WHEN.write(&mut b[0x50..0x58]);
        b
    }

    fn places(b: &mut [u8], from: usize, list: &[(u32, u16, u16)]) {
        for (i, (zone, part, count)) in list.iter().enumerate() {
            let at = 0x28 + (from + i) * 8;
            put32(b, at, *zone);
            put(b, at + 4, &part.to_le_bytes());
            put(b, at + 6, &count.to_le_bytes());
        }
    }

    fn inode(at: u32, mode: u16, size: usize, total: usize, list: &[(u32, u16, u16)]) -> Vec<u8> {
        let mut b = vec![0; 1024];
        put32(&mut b, 4, INODE_MAGIC);
        places(&mut b, 0, &[(at, 0, 1)]);
        places(&mut b, 1, list);
        put(&mut b, 0x3b8, &(mode | 0x1ff).to_le_bytes());
        WHEN.write(&mut b[0x3d0..0x3d8]);
        put32(&mut b, 0x3d8, size as u32);
        put32(&mut b, 0x3e4, total as u32);
        sum(&mut b);
        b
    }

    /// Rows of 512 bytes, each filled to its end by its last entry.
    fn rows(rows: &[&[(u32, &str)]]) -> Vec<u8> {
        let mut out = Vec::new();
        for row in rows {
            let mut b = vec![0; 512];
            let mut o = 0;
            for (i, (at, name)) in row.iter().enumerate() {
                let own = (8 + name.len()).next_multiple_of(4);
                let length = if i + 1 == row.len() { 512 - o } else { own };
                put32(&mut b, o, *at);
                b[o + 5] = name.len() as u8;
                put(&mut b, o + 6, &(length as u16 | 0x2000).to_le_bytes());
                put(&mut b, o + 8, name.as_bytes());
                o += length;
            }
            out.extend(b);
        }
        out
    }

    fn bytes(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i / 7) as u8).collect()
    }

    /// PP.TEST has an attribute area and, in its top folder: hello.bin (partly in the sub-partition), many.bin (more
    /// places than one inode holds), a link, and the folder SAVES with one file, which also names SAVES again.
    fn image() -> Vec<u8> {
        let mut d = vec![0; (SUB + SUB_LENGTH) * 512];
        let mut mbr = header("__mbr", 0, 256, 1, 0, MAIN);
        sum(&mut mbr);
        put(&mut d, 0, &mbr);
        let mut main = header("PP.TEST", MAIN, MAIN_LENGTH, 0x100, 0, SUB);
        put32(&mut main, 0x4c, 1);
        put32(&mut main, 0x200, SUB as u32);
        put32(&mut main, 0x204, SUB_LENGTH as u32);
        sum(&mut main);
        put(&mut d, MAIN * 512, &main);
        let mut sub = header("PP.TEST", SUB, SUB_LENGTH, 0x100, 1, 0);
        sum(&mut sub);
        put(&mut d, SUB * 512, &sub);

        let area = MAIN * 512 + 0x1000;
        put(&mut d, area, b"PS2ICON3D");
        let sys = b"PS2X\r\ntitle0 = Test\r\ntitle1=Game\r\n";
        for (i, (at, size)) in [(0x200, 5), (0x400, sys.len()), (0, 0), (0x600, 5 << 20)]
            .into_iter()
            .enumerate()
        {
            put32(&mut d, area + 0x10 + i * 8, at);
            put32(&mut d, area + 0x14 + i * 8, size as u32);
        }
        put(&mut d, area + 0x200, b"BOOT2");
        put(&mut d, area + 0x400, sys);

        let sb = MAIN * 512 + SUPERBLOCK as usize;
        put32(&mut d, sb, PFS_MAGIC);
        put32(&mut d, sb + 4, 3);
        put32(&mut d, sb + 16, ZONE as u32);
        put32(&mut d, sb + 20, 1);
        put32(&mut d, sb + 24, Z + 10);
        put32(&mut d, sb + 32, Z);
        put(&mut d, sb + 38, &1u16.to_le_bytes());

        let mut zone = |n: u32, b: &[u8]| put(&mut d, MAIN * 512 + n as usize * ZONE, b);
        let top = rows(&[
            &[(Z, "."), (Z, ".."), (Z + 2, "hello.bin"), (Z + 4, "SAVES")],
            &[
                (0, ""),
                (Z + 6, "many.bin"),
                (Z + 8, "link"),
                (9999, "lost"),
            ],
        ]);
        zone(Z, &inode(Z, 0x1000, top.len(), 2, &[(Z + 1, 0, 1)]));
        zone(Z + 1, &top);
        zone(
            Z + 2,
            &inode(Z + 2, 0x2000, 20_000, 3, &[(Z + 3, 0, 1), (2, 1, 2)]),
        );
        zone(Z + 3, &bytes(20_000)[..ZONE]);
        let saves = rows(&[&[(Z + 4, "."), (Z, ".."), (Z + 9, "slot 1"), (Z + 4, "again")]]);
        zone(
            Z + 4,
            &inode(Z + 4, 0x1000, saves.len(), 2, &[(Z + 5, 0, 1)]),
        );
        zone(Z + 5, &saves);
        // 150 places of one zone: 113 in the first inode, itself apart, then 37 in the next.
        let list: Vec<(u32, u16, u16)> = (0..150).map(|i| (Z + 20 + i, 0, 1)).collect();
        let mut many = inode(
            Z + 6,
            0x2000,
            150 * ZONE - 5,
            1 + 113 + 1 + 37,
            &list[..113],
        );
        put32(&mut many, 0x10, Z + 7);
        put(&mut many, 0x16, &1u16.to_le_bytes());
        sum(&mut many);
        zone(Z + 6, &many);
        let mut more = vec![0; 1024];
        put32(&mut more, 4, MORE_MAGIC);
        places(&mut more, 0, &[(Z + 7, 0, 1)]);
        places(&mut more, 1, &list[113..]);
        zone(Z + 7, &more);
        for (i, l) in list.iter().enumerate() {
            zone(l.0, &[i as u8; ZONE]);
        }
        zone(Z + 8, &inode(Z + 8, 0x4000, 0, 1, &[]));
        zone(Z + 9, &inode(Z + 9, 0x2000, 0, 1, &[]));
        put(&mut d, SUB * 512 + 2 * ZONE, &bytes(20_000)[ZONE..]);
        d
    }

    fn disk(b: Vec<u8>) -> Disk<Cursor<Vec<u8>>> {
        Disk::new(Cursor::new(b)).unwrap()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cds-hdd-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read(d: &mut Disk<Cursor<Vec<u8>>>, p: &Partition, item: &Item) -> Result<Vec<u8>, String> {
        let pfs = d.pfs(p)?;
        let mut out = Vec::new();
        d.file(p, Some(&pfs), item, &mut |b| {
            out.extend_from_slice(b);
            Ok(())
        })?;
        Ok(out)
    }

    #[test]
    fn lists_partitions_with_their_sub_partitions() {
        let t = disk(image()).table().unwrap();
        assert_eq!(t.problems, Vec::<String>::new());
        let shown: Vec<_> = t
            .partitions
            .iter()
            .map(|p| (p.name.as_str(), p.kind_name(), p.size()))
            .collect();
        assert_eq!(shown, [("PP.TEST", "PFS".to_owned(), 10 << 20)]);
        assert_eq!(t.partitions[0].created, WHEN);
        assert_eq!(t.partitions[0].parts.len(), 2);
    }

    #[test]
    fn lists_folders_and_reads_files() {
        let mut d = disk(image());
        let p = d.table().unwrap().partitions[0].clone();
        let pfs = d.pfs(&p).unwrap();
        let top = d.root(&p, &pfs).unwrap();
        let shown: Vec<_> = top
            .iter()
            .map(|i| (i.name.as_str(), i.kind, i.size))
            .collect();
        assert_eq!(
            shown,
            [
                ("SAVES", Kind::Folder, 0),
                ("hello.bin", Kind::File, 20_000),
                ("link", Kind::Other, 0),
                ("lost", Kind::Other, 0),
                ("many.bin", Kind::File, 150 * ZONE as u64 - 5),
            ]
        );
        assert_eq!(top[1].modified, WHEN);
        assert!(top[3].problem.as_ref().unwrap().contains("past the end"));
        assert_eq!(read(&mut d, &p, &top[1]).unwrap(), bytes(20_000));
        let many = read(&mut d, &p, &top[4]).unwrap();
        assert_eq!(many.len(), 150 * ZONE - 5);
        assert!(many.iter().enumerate().all(|(i, b)| *b == (i / ZONE) as u8));
        let saves = d.list(&p, &pfs, &top[0]).unwrap();
        assert_eq!(
            saves.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
            ["again", "slot 1"]
        );
        assert_eq!(read(&mut d, &p, &saves[1]).unwrap(), b"");
        assert!(d.list(&p, &pfs, &top[1]).is_err());
    }

    #[test]
    fn reads_the_files_in_front_of_a_game() {
        let mut d = disk(image());
        let p = d.table().unwrap().partitions[0].clone();
        let files = d.attributes(&p).unwrap();
        let names: Vec<_> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["system.cnf", "icon.sys", "del.ico"]);
        assert_eq!(read(&mut d, &p, &files[0]).unwrap(), b"BOOT2");
        let sys = read(&mut d, &p, &files[1]).unwrap();
        assert!(sys.starts_with(b"PS2X"));
        assert!(files[2].problem.is_some());
        assert!(read(&mut d, &p, &files[2]).is_err());
    }

    #[test]
    fn copies_a_partition_out_and_names_what_it_leaves() {
        let dir = temp("copy");
        let p = disk(image()).table().unwrap().partitions[0].clone();
        let progress = Progress::default();
        let go = || copy_out(disk(image()), &p, &What::Partition, &dir, &progress).unwrap();
        let done = go();
        assert_eq!(done.path, dir.join("PP.TEST"));
        // system.cnf, icon.sys, hello.bin, many.bin and slot 1.
        assert_eq!((done.files, done.stopped), (5, false));
        assert_eq!(done.skipped.len(), 4, "{:?}", done.skipped);
        assert_eq!(
            fs::read(done.path.join("hello.bin")).unwrap(),
            bytes(20_000)
        );
        assert_eq!(
            fs::read(done.path.join("_header").join("system.cnf")).unwrap(),
            b"BOOT2"
        );
        assert!(!done.path.join("_header").join("del.ico").exists());
        assert!(done.path.join("SAVES").join("slot 1").exists());
        assert!(done.skipped.iter().any(|s| s.contains("inside itself")));
        assert_eq!(progress.bytes.load(Ordering::Relaxed), done.bytes);
        // A second copy goes beside the first.
        assert_eq!(go().path, dir.join("PP.TEST (2)"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_stopped_copy_leaves_no_half_file() {
        let dir = temp("stop");
        let mut d = disk(image());
        let p = d.table().unwrap().partitions[0].clone();
        let pfs = d.pfs(&p).unwrap();
        let hello = d.root(&p, &pfs).unwrap()[1].clone();
        let progress = Progress::default();
        let one = copy_out(d, &p, &What::One(hello.clone()), &dir, &progress).unwrap();
        assert_eq!((one.path, one.files), (dir.join("hello.bin"), 1));
        progress.stop.store(true, Ordering::Relaxed);
        let done = copy_out(disk(image()), &p, &What::One(hello), &dir, &progress).unwrap();
        assert!(done.stopped);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn broken_disks_are_shown_as_far_as_they_read() {
        // Cut short inside the main partition.
        let mut cut = image();
        cut.truncate(SUB * 512 - 512);
        let t = disk(cut).table().unwrap();
        assert_eq!(t.partitions.len(), 1);
        assert_eq!(t.problems.len(), 2, "{:?}", t.problems);
        // A table that leads back.
        let mut circle = image();
        put32(&mut circle, SUB * 512 + 8, MAIN as u32);
        let t = disk(circle).table().unwrap();
        assert!(
            t.problems.iter().any(|p| p.contains("circle")),
            "{:?}",
            t.problems
        );
        // Inodes that are none, and a size with nothing behind it.
        let mut bad = image();
        put32(&mut bad, MAIN * 512 + (Z as usize + 4) * ZONE + 4, 0);
        put32(
            &mut bad,
            MAIN * 512 + (Z as usize + 2) * ZONE + 0x3d8,
            90_000,
        );
        let mut d = disk(bad);
        let p = d.table().unwrap().partitions[0].clone();
        let pfs = d.pfs(&p).unwrap();
        let top = d.root(&p, &pfs).unwrap();
        let find = |n: &str| top.iter().find(|i| i.name == n).unwrap().clone();
        assert_eq!(find("SAVES").kind, Kind::Other);
        assert!(find("hello.bin").problem.unwrap().contains("check"));
        assert!(
            read(&mut d, &p, &find("hello.bin"))
                .unwrap_err()
                .contains("before its size")
        );
    }

    #[test]
    fn tells_a_journal_with_writes_left() {
        let mut d = image();
        let at = MAIN * 512 + (Z as usize + 10) * ZONE;
        put32(&mut d, at, JOURNAL_MAGIC);
        let unclean = |b: &[u8]| {
            let mut d = disk(b.to_vec());
            let p = d.table().unwrap().partitions[0].clone();
            d.pfs(&p).unwrap().unclean
        };
        assert!(!unclean(&d));
        d[at + 4] = 2;
        assert!(unclean(&d));
    }

    #[test]
    fn says_what_a_file_is_instead() {
        let e = |b: Vec<u8>| disk(b).table().err().unwrap();
        assert!(e(vec![0; 4096]).contains("APA"));
        assert!(e(vec![0; 10]).contains("APA"));
        let mut chd = vec![0; 4096];
        put(&mut chd, 0, b"MComprHD");
        assert!(e(chd).contains("CHD"));
        // A partition made, and never formatted.
        let mut raw = image();
        put32(&mut raw, MAIN * 512 + SUPERBLOCK as usize, 0);
        let mut d = disk(raw);
        let p = d.table().unwrap().partitions[0].clone();
        assert!(d.pfs(&p).err().unwrap().contains("not formatted"));
    }
}
