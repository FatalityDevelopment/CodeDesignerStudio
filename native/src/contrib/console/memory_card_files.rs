//! Memory cards on disk, for the Memory Card browser: a card in one file (memory_card.rs), or a folder card as PCSX2
//! and Ps2Emulator keep one (each save a folder of its files). Reading takes either; a change is made on a copy, is
//! read again and compared, and only then takes the old one's place, with a backup made before the first.
//!
//! A folder card's own files start with `_pcsx2_`: `_pcsx2_superblock` in the card's folder, and in a save's folder
//! `_pcsx2_index` (YAML: the save's times under `$ROOT`, each file's place and times under its name), and for entries
//! with more to them `_pcsx2_meta_directory` and `_pcsx2_meta/<file>` (the card's 512 bytes).

use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

use super::memory_card::{self as card, Card, Change, Contents, Entry, Save, SaveFile, Time};
use crate::base::safe_file;

const PREFIX: &str = "_pcsx2_";
const SUPERBLOCK: &str = "_pcsx2_superblock";
const INDEX: &str = "_pcsx2_index";
const META_FOLDER: &str = "_pcsx2_meta_directory";
const META_FILES: &str = "_pcsx2_meta";
/// More than any card holds: a folder with more in it is no card.
const TOO_MUCH: u64 = 128 << 20;

#[derive(Clone)]
enum Kind {
    Image(Box<Card>),
    Folder,
}

/// A card as it was read.
#[derive(Clone)]
pub struct Opened {
    pub path: PathBuf,
    pub contents: Contents,
    kind: Kind,
}

impl Opened {
    /// What sort of card it is, for the page.
    pub fn about(&self) -> String {
        match &self.kind {
            Kind::Image(c) => format!(
                "{} MB{}",
                c.capacity() >> 20,
                if c.has_ecc() { "" } else { ", no ECC" }
            ),
            Kind::Folder => "folder".into(),
        }
    }
}

/// Whether `path` is a card file nothing was written to yet, which can be formatted.
pub fn can_format(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= 2 * TOO_MUCH)
        && fs::read(path).is_ok_and(|b| card::unformatted(&b).is_some())
}

/// Formats an empty card file, at the size it has. The empty file is kept beside it, as before any change.
pub fn format(path: &Path) -> Result<(Opened, PathBuf), String> {
    let image = fs::read(path).map_err(|e| format!("{} cannot be read: {e}", path.display()))?;
    let (megabytes, ecc) =
        card::unformatted(&image).ok_or("This card is not empty, so Studio does not format it.")?;
    let new = card::format(megabytes, ecc)?;
    let backup = write_backup(path, |to| write_new(to, &image))?;
    safe_file::write(path, new.image())
        .map_err(|e| format!("The card could not be written: {e}"))?;
    Ok((open(path)?, backup))
}

pub fn open(path: &Path) -> Result<Opened, String> {
    let fail = |e: io::Error| format!("{} cannot be read: {e}", path.display());
    let meta = fs::metadata(path).map_err(fail)?;
    let (kind, contents) = if meta.is_dir() {
        (Kind::Folder, read_folder(path)?)
    } else {
        if meta.len() > 2 * TOO_MUCH {
            return Err("This file is too large to be a memory card.".into());
        }
        let card = Card::open(fs::read(path).map_err(fail)?)?;
        let contents = card.contents();
        (Kind::Image(Box::new(card)), contents)
    };
    Ok(Opened {
        path: path.to_owned(),
        contents,
        kind,
    })
}

/// Makes `change` on the card, and gives the card as it is then and where the backup is. `backup` is the one made
/// before an earlier change.
pub fn change(
    old: &Opened,
    change: &Change,
    backup: Option<PathBuf>,
) -> Result<(Opened, PathBuf), String> {
    let now = open(&old.path)?;
    let same = match (&old.kind, &now.kind) {
        (Kind::Image(a), Kind::Image(b)) => a.image() == b.image(),
        (Kind::Folder, Kind::Folder) => old.contents == now.contents,
        _ => false,
    };
    if !same {
        return Err(
            "The card was changed by another program since it was read here. Press Refresh, then try again.".into(),
        );
    }
    let expected = change.expected(&now.contents)?;
    match &now.kind {
        Kind::Image(c) => {
            let new = card::change(c, change)?;
            let backup = keep_backup(&now, backup)?;
            safe_file::write(&old.path, new.image())
                .map_err(|e| format!("The card could not be written: {e}"))?;
            if fs::read(&old.path).ok().as_deref() != Some(new.image()) {
                return Err(format!(
                    "The card did not read back as it was written. The card before the change is {}.",
                    backup.display()
                ));
            }
            Ok((open(&old.path)?, backup))
        }
        Kind::Folder => {
            let backup = match change {
                Change::Delete(name) => {
                    let backup = keep_backup(&now, backup)?;
                    remove_save(&old.path, name)?;
                    backup
                }
                Change::Add { save, .. } => {
                    let need = save.clusters_needed() * 1024;
                    let had = now
                        .contents
                        .saves
                        .iter()
                        .find(|s| s.is_called(&save.name()))
                        .map_or(0, |s| s.clusters_needed() * 1024);
                    if need > now.contents.free + had {
                        return Err(format!(
                            "{} needs {} KB, and the card has {} KB free.",
                            save.name(),
                            need / 1024,
                            (now.contents.free + had) / 1024
                        ));
                    }
                    let backup = keep_backup(&now, backup)?;
                    put_save(&old.path, save)?;
                    backup
                }
            };
            let new = open(&old.path)?;
            if !card::same_saves(&new.contents.saves, &expected) {
                return Err(format!(
                    "The card did not read back as it should. The card before the change is {}.",
                    backup.display()
                ));
            }
            Ok((new, backup))
        }
    }
}

/// The backup already made while it is still there, else a new one beside the card. Never over another file.
fn keep_backup(card: &Opened, made: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(made) = made.filter(|p| p.exists()) {
        return Ok(made);
    }
    write_backup(&card.path, |to| match &card.kind {
        Kind::Image(c) => write_new(to, c.image()),
        Kind::Folder => copy_folder(&card.path, to),
    })
}

fn write_new(to: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = fs::File::create_new(to)?;
    io::Write::write_all(&mut f, bytes)?;
    f.sync_all()
}

fn write_backup(path: &Path, make: impl Fn(&Path) -> io::Result<()>) -> Result<PathBuf, String> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let extension = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let to = (1..)
        .map(|n| path.with_file_name(format!("{stem} backup {n}{extension}")))
        .find(|p| !p.exists())
        .unwrap_or_default();
    make(&to)
        .map(|()| to)
        .map_err(|e| format!("No backup of the card could be made, so it was not changed: {e}"))
}

fn copy_folder(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir(to)?;
    for item in fs::read_dir(from)? {
        let item = item?;
        let to = to.join(item.file_name());
        if item.file_type()?.is_dir() {
            copy_folder(&item.path(), &to)?;
        } else {
            fs::copy(item.path(), &to)?;
        }
    }
    Ok(())
}

// ── Folder cards ─────────────────────────────────────────────────────────────

/// A name Windows takes as it is.
fn safe_name(name: &str) -> bool {
    host_name(name) == name && !name.starts_with(PREFIX)
}

/// `name` as a file name on this machine: what Windows does not take in one becomes "_".
pub fn host_name(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    while out.ends_with(['.', ' ']) {
        out.pop();
        out.push('_');
    }
    let stem = out
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|d| {
            stem.strip_prefix(d)
                .is_some_and(|n| n.chars().count() == 1 && n != "0")
        });
    if out.is_empty() || device {
        out.insert(0, '_');
    }
    out
}

#[derive(Clone, Copy, Default)]
struct Listed {
    order: Option<u64>,
    created: Option<Time>,
    modified: Option<Time>,
}

/// A `_pcsx2_index`: `name:` lines with `key: value` lines under them, or old ones' `{name: {key: value, ...}, ...}`.
/// Anything else in it is passed over, which leaves the files' own times.
fn parse_index(text: &str) -> HashMap<String, Listed> {
    if text.contains('{') {
        // The same lines, taken out of their braces: a name is what stands before an inner one.
        let mut lines = String::new();
        for part in text.trim().trim_start_matches('{').split('}') {
            if let Some((name, values)) = part.split_once('{') {
                lines += name
                    .trim_start_matches([',', ' ', '\t', '\r', '\n'])
                    .trim_end();
                for value in values.split(',') {
                    lines += "\n  ";
                    lines += value.trim();
                }
                lines.push('\n');
            }
        }
        if !lines.contains('{') {
            return parse_index(&lines);
        }
    }
    let mut out: HashMap<String, Listed> = HashMap::new();
    let mut current = None;
    for line in text.lines() {
        let Some((key, value)) = line.rsplit_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if !line.starts_with([' ', '\t']) {
            let name = key
                .strip_prefix(['"', '\''])
                .and_then(|k| k.strip_suffix(['"', '\'']))
                .unwrap_or(key)
                .replace("\\\"", "\"")
                .replace("\\\\", "\\");
            let name = if name == "%ROOT" {
                "$ROOT".into()
            } else {
                name
            };
            out.insert(name.clone(), Listed::default());
            current = Some(name);
        } else if let Some(entry) = current.as_ref().and_then(|c| out.get_mut(c)) {
            let time = || value.parse().ok().map(Time::from_seconds);
            match key {
                "order" => entry.order = value.parse().ok(),
                "timeCreated" => entry.created = time(),
                "timeModified" => entry.modified = time(),
                _ => {}
            }
        }
    }
    out
}

fn format_index(save: &Save) -> String {
    let times = |e: &Entry| {
        format!(
            "  timeCreated: {}\n  timeModified: {}\n",
            e.created().to_seconds(),
            e.modified().to_seconds()
        )
    };
    let mut out = format!("$ROOT:\n{}", times(&save.entry));
    for (i, f) in save.files.iter().enumerate() {
        let name = f.name.replace('\\', "\\\\").replace('"', "\\\"");
        out += &format!("\"{name}\":\n  order: {}\n{}", i + 1, times(&f.entry));
    }
    out
}

/// The card's own entry for a file or folder, when one was kept.
fn kept_entry(path: &Path) -> Option<Entry> {
    fs::read(path)
        .ok()
        .filter(|b| b.len() == 512)
        .map(|b| Entry::parse(&b))
}

fn read_save(dir: &Path, name: &str) -> io::Result<Save> {
    let index = fs::read_to_string(dir.join(INDEX))
        .map(|t| parse_index(&t))
        .unwrap_or_default();
    let written = |m: &fs::Metadata| {
        m.modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            // In Japan time, as the card's own.
            .map(|d| Time::from_seconds(d.as_secs() as i64 + 9 * 3600))
            .unwrap_or_default()
    };
    let times = |listed: Option<&Listed>, meta: &fs::Metadata| {
        let l = listed.copied().unwrap_or_default();
        let own = written(meta);
        (l.created.unwrap_or(own), l.modified.unwrap_or(own))
    };
    let (created, modified) = times(index.get("$ROOT"), &fs::metadata(dir)?);
    let entry = kept_entry(&dir.join(META_FOLDER))
        .filter(|e| e.name() == name)
        .unwrap_or_else(|| Entry::folder(name, created, modified));
    let mut files = Vec::new();
    let mut folders = 0;
    for item in fs::read_dir(dir)? {
        let item = item?;
        let file = item.file_name().to_string_lossy().into_owned();
        if file.starts_with(PREFIX) {
            continue;
        }
        let meta = item.metadata()?;
        if meta.is_dir() {
            folders += 1;
            continue;
        }
        let listed = index.get(&file);
        let (created, modified) = times(listed, &meta);
        let entry = kept_entry(&dir.join(META_FILES).join(&file))
            .filter(|e| e.name() == file)
            .unwrap_or_else(|| Entry::file(&file, created, modified));
        let data = fs::read(item.path())?;
        files.push((
            listed.and_then(|l| l.order).unwrap_or(u64::MAX),
            SaveFile::new(entry, data),
        ));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.cmp(&b.1.name)));
    let mut save = Save::new(entry, files.into_iter().map(|f| f.1).collect());
    save.folders = folders;
    save.taken = save.clusters_needed() * 1024;
    Ok(save)
}

fn read_folder(dir: &Path) -> Result<Contents, String> {
    let fail = |e: io::Error| format!("{} cannot be read: {e}", dir.display());
    let mut names = Vec::new();
    let mut files = 0;
    for item in fs::read_dir(dir).map_err(fail)? {
        let item = item.map_err(fail)?;
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with(PREFIX) {
            continue;
        }
        if item.file_type().map_err(fail)?.is_dir() {
            names.push(name);
        } else {
            files += 1;
        }
    }
    names.sort();
    // Any folder can be picked: only one with a card's marks is read as one.
    let marked = dir.join(SUPERBLOCK).is_file()
        || names.is_empty() && files == 0
        || names
            .iter()
            .any(|n| dir.join(n).join(INDEX).is_file() || dir.join(n).join("icon.sys").is_file());
    if !marked {
        return Err("This folder is not a memory card: no folder in it is a PS2 save.".into());
    }
    let mut left = TOO_MUCH;
    for name in &names {
        for item in fs::read_dir(dir.join(name)).map_err(fail)? {
            let size = item.and_then(|i| i.metadata()).map_err(fail)?.len();
            left = left
                .checked_sub(size)
                .ok_or("This folder holds more than a memory card does.")?;
        }
    }
    let mut out = Contents {
        room: 8001 * 1024,
        ..Contents::default()
    };
    for name in &names {
        out.saves.push(
            read_save(&dir.join(name), name).map_err(|e| format!("{name} cannot be read: {e}"))?,
        );
    }
    // As it comes out on the 8 MB card the emulator makes of the folder.
    let root = (out.saves.len() + 2).div_ceil(2);
    let used = root + out.saves.iter().map(Save::clusters_needed).sum::<usize>();
    out.free = out.room.saturating_sub(used * 1024);
    if used > 8001 {
        out.notes.push(
            "The saves are more than an 8 MB card holds: the emulator leaves some out.".into(),
        );
    }
    Ok(out)
}

/// Takes a save's folder off the card: under a name no emulator reads first, which happens at once.
fn remove_save(dir: &Path, name: &str) -> Result<(), String> {
    let gone = free_name(dir, "deleted");
    fs::rename(dir.join(name), &gone).map_err(|e| format!("{name} could not be deleted: {e}"))?;
    fs::remove_dir_all(&gone).map_err(|e| {
        format!(
            "{name} is off the card, but {} could not be removed: {e}",
            gone.display()
        )
    })
}

fn free_name(dir: &Path, what: &str) -> PathBuf {
    (1..)
        .map(|n| dir.join(format!("{PREFIX}{what}_{n}")))
        .find(|p| !p.exists())
        .unwrap_or_default()
}

/// Writes a save's folder beside where it goes, reads it again, and puts it in place of the old one.
fn put_save(dir: &Path, save: &Save) -> Result<(), String> {
    let name = save.name();
    if let Some(bad) = std::iter::once(&name)
        .chain(save.files.iter().map(|f| &f.name))
        .find(|n| !safe_name(n))
    {
        return Err(format!(
            "\"{bad}\" cannot be a file name on this machine, which a folder card needs."
        ));
    }
    let new = free_name(dir, "new");
    let written = write_save(&new, save).and_then(|()| read_save(&new, &name));
    let result = match written {
        Ok(read) if read == *save => {
            let place = dir.join(&name);
            if place.exists() {
                let old = free_name(dir, "deleted");
                fs::rename(&place, &old)
                    .and_then(|()| {
                        fs::rename(&new, &place).inspect_err(|_| {
                            let _ = fs::rename(&old, &place);
                        })
                    })
                    .map(|()| {
                        let _ = fs::remove_dir_all(&old);
                    })
            } else {
                fs::rename(&new, &place)
            }
            .map_err(|e| format!("{name} could not be put on the card: {e}"))
        }
        Ok(_) => Err(format!("{name} did not read back as it was written.")),
        Err(e) => Err(format!("{name} could not be written: {e}")),
    };
    if result.is_err() {
        let _ = fs::remove_dir_all(&new);
    }
    result
}

fn write_save(dir: &Path, save: &Save) -> io::Result<()> {
    fs::create_dir(dir)?;
    let write = |path: PathBuf, bytes: &[u8]| write_new(&path, bytes);
    for f in &save.files {
        write(dir.join(&f.name), &f.data)?;
        if f.entry.is_special() {
            fs::create_dir_all(dir.join(META_FILES))?;
            write(dir.join(META_FILES).join(&f.name), f.entry.raw())?;
        }
    }
    if save.entry.is_special() {
        write(dir.join(META_FOLDER), save.entry.raw())?;
    }
    write(dir.join(INDEX), format_index(save).as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contrib::console::memory_card::{blank, sample_save};

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cds-card-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn add(save: Save, replace: bool) -> Change {
        Change::Add {
            save: Box::new(save),
            replace,
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut out: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        out.sort();
        out
    }

    #[test]
    fn reads_an_index_in_both_styles() {
        let block = parse_index(
            "$ROOT:\n  timeCreated: 100\n  timeModified: 200\n\"icon.sys\":\n  order: 2\n  timeModified: 5\nBESLES-12345:\n  order: 1\n",
        );
        let root = block["$ROOT"];
        assert_eq!(root.created, Some(Time::from_seconds(100)));
        assert_eq!(root.modified, Some(Time::from_seconds(200)));
        assert_eq!(block["icon.sys"].order, Some(2));
        assert_eq!(block["icon.sys"].created, None);
        assert_eq!(block["BESLES-12345"].order, Some(1));
        let flow = parse_index(
            "{%ROOT: {timeCreated: 1, timeModified: 2}, data.bin: {order: 3, timeCreated: 4, timeModified: 5}}",
        );
        assert_eq!(flow["$ROOT"].created, Some(Time::from_seconds(1)));
        assert_eq!(flow["data.bin"].order, Some(3));
        assert_eq!(flow["data.bin"].modified, Some(Time::from_seconds(5)));
        assert_eq!(flow.len(), 2);
    }

    #[test]
    fn an_empty_card_file_is_formatted_at_its_size() {
        let dir = temp("format");
        let path = dir.join("New.ps2");
        fs::write(&path, vec![0xff; 16 << 20]).unwrap();
        assert!(can_format(&path));
        let (card, backup) = format(&path).unwrap();
        assert_eq!(card.about(), "16 MB, no ECC");
        assert!(card.contents.saves.is_empty() && card.contents.problems.is_empty());
        assert_eq!(fs::metadata(&path).unwrap().len(), 16 << 20);
        assert!(fs::read(backup).unwrap().iter().all(|b| *b == 0xff));
        // Not again: it is a card now.
        assert!(!can_format(&path) && format(&path).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_card_file_is_backed_up_once_and_changed() {
        let dir = temp("file");
        let path = dir.join("Card.ps2");
        let empty = blank(8, true);
        fs::write(&path, empty.image()).unwrap();
        let opened = open(&path).unwrap();
        assert_eq!(opened.about(), "8 MB");
        let (a, b) = (
            sample_save("A", "A", &[("a", 9)]),
            sample_save("B", "B", &[]),
        );
        let (one, backup) = change(&opened, &add(a.clone(), false), None).unwrap();
        assert_eq!(backup, dir.join("Card backup 1.ps2"));
        let (two, again) = change(&one, &add(b.clone(), false), Some(backup.clone())).unwrap();
        assert_eq!(again, backup);
        assert_eq!(two.contents.saves, [a, b]);
        assert_eq!(fs::read(&backup).unwrap(), empty.image());
        assert_eq!(names(&dir), ["Card backup 1.ps2", "Card.ps2"]);
        // What is on disk is no longer what was read first.
        let e = change(&opened, &Change::Delete("A".into()), None)
            .err()
            .unwrap();
        assert!(e.contains("another program"), "{e}");
        // Refused changes leave the file and make no backup.
        let before = fs::read(&path).unwrap();
        assert!(change(&two, &Change::Delete("C".into()), None).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        // Another session's first change keeps the older backup.
        let (_, next) = change(&two, &Change::Delete("A".into()), None).unwrap();
        assert_eq!(next, dir.join("Card backup 2.ps2"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_damaged_card_file_stays_as_it_is() {
        let dir = temp("damaged");
        let path = dir.join("Card.ps2");
        let mut image = blank(8, true).image().to_vec();
        image.truncate(5_000_016);
        fs::write(&path, &image).unwrap();
        let opened = open(&path).unwrap();
        assert!(!opened.contents.problems.is_empty());
        let e = change(&opened, &add(sample_save("A", "A", &[]), false), None)
            .err()
            .unwrap();
        assert!(e.contains("damaged"), "{e}");
        assert_eq!(fs::read(&path).unwrap(), image);
        assert_eq!(names(&dir), ["Card.ps2"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folder_cards_read_and_change() {
        let dir = temp("folder");
        let path = dir.join("Mcd001.ps2");
        fs::create_dir(&path).unwrap();
        fs::write(path.join(SUPERBLOCK), [0; 512]).unwrap();
        let empty = open(&path).unwrap();
        assert_eq!(
            (empty.about().as_str(), empty.contents.free),
            ("folder", 8000 * 1024)
        );
        let a = sample_save("BASLUS-20001A", "A", &[("z", 9), ("b", 3000)]);
        let (one, backup) = change(&empty, &add(a.clone(), false), None).unwrap();
        // The files keep their order and times.
        assert_eq!(one.contents.saves, std::slice::from_ref(&a));
        assert_eq!(names(&path), ["BASLUS-20001A", SUPERBLOCK]);
        assert_eq!(names(&backup), [SUPERBLOCK]);
        // Copy protection is a bit of the card's entry, which the folder keeps in a file of its own.
        let mut raw = a.entry.raw().to_vec();
        raw[0] |= 8;
        let mut special = sample_save("BASLUS-20001A", "New", &[("c", 4)]);
        special.entry = Entry::parse(&raw);
        assert!(change(&one, &add(special.clone(), false), None).is_err());
        let (two, _) = change(&one, &add(special.clone(), true), Some(backup.clone())).unwrap();
        assert_eq!(two.contents.saves, [special]);
        assert!(path.join("BASLUS-20001A").join(META_FOLDER).is_file());
        let (none, _) = change(&two, &Change::Delete("BASLUS-20001A".into()), None).unwrap();
        assert!(none.contents.saves.is_empty());
        assert_eq!(names(&path), [SUPERBLOCK]);
        let e = change(&none, &add(sample_save("A:B", "", &[]), false), None)
            .err()
            .unwrap();
        assert!(e.contains("file name"), "{e}");
        let e = change(
            &none,
            &add(sample_save("A", "", &[("a", 9 << 20)]), false),
            None,
        );
        assert!(e.err().unwrap().contains("KB free"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn other_folders_are_not_cards() {
        let dir = temp("other");
        fs::create_dir(dir.join("Pictures")).unwrap();
        fs::write(dir.join("Pictures").join("a.png"), "x").unwrap();
        assert!(open(&dir).err().unwrap().contains("not a memory card"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn index_files_parse() {
        let index = parse_index(
            "%ROOT:\n  timeCreated: 1502572530\n\"a:b\":\n  order: 2\n  timeModified: 0\nicon.sys:\n  order: 1\n",
        );
        assert_eq!(
            index["$ROOT"].created.unwrap().to_string(),
            "2017-08-12 21:15"
        );
        assert_eq!(index["a:b"].order, Some(2));
        assert_eq!(index["icon.sys"].order, Some(1));
    }

    #[test]
    fn names_windows_does_not_take_are_changed() {
        for (name, host) in [
            ("BASLUS-20001A", "BASLUS-20001A"),
            ("a/b\\c:d", "a_b_c_d"),
            ("..", "._"),
            ("con.txt", "_con.txt"),
            ("COM1", "_COM1"),
            ("", "_"),
            ("a. ", "a._"),
        ] {
            assert_eq!(host_name(name), host, "{name:?}");
        }
    }
}
