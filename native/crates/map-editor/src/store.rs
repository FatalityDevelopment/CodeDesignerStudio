//! Files on this computer and in disc images, read the same way: a disc image is a folder with what is on the disc, so
//! that `game.iso/RUN/SP/M51/M51.ZDB` is a file.

use std::{
    collections::HashMap,
    fs::File,
    io::{Error, ErrorKind, Read, Result, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::SystemTime,
};

use crate::disc::Disc;

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub name: String,
    pub is_folder: bool,
    pub size: u64,
}

type Known = HashMap<PathBuf, (Option<SystemTime>, Arc<Disc>)>;
static DISCS: Mutex<Option<Known>> = Mutex::new(None);

fn is_image(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("iso"))
        && path.is_file()
}

/// The disc image a path goes into, and the path on the disc, which is empty for the image itself.
pub fn split(path: &Path) -> Option<(PathBuf, String)> {
    let image = path.ancestors().find(|p| is_image(p))?;
    let inside = path.strip_prefix(image).ok()?;
    let parts: Vec<_> = inside.iter().map(|p| p.to_string_lossy()).collect();
    Some((image.to_owned(), parts.join("/").to_uppercase()))
}

/// The disc in an image, which is read again when the image changed.
pub fn disc(image: &Path) -> Result<Arc<Disc>> {
    let now = std::fs::metadata(image)?.modified().ok();
    let mut known = DISCS.lock().unwrap_or_else(PoisonError::into_inner);
    let known = known.get_or_insert_default();
    if let Some((time, d)) = known.get(image)
        && *time == now
    {
        return Ok(d.clone());
    }
    let d = Arc::new(Disc::open(image).map_err(Error::other)?);
    known.insert(image.to_owned(), (now, d.clone()));
    Ok(d)
}

fn missing(path: &Path) -> Error {
    Error::new(
        ErrorKind::NotFound,
        format!("{} is not there", path.display()),
    )
}

pub fn is_file(path: &Path) -> bool {
    match split(path) {
        Some((image, inside)) if !inside.is_empty() => {
            disc(&image).is_ok_and(|d| d.find(&inside).is_some())
        }
        _ => path.is_file(),
    }
}

/// Whether it is a folder; a disc image is not.
pub fn is_folder(path: &Path) -> bool {
    match split(path) {
        Some((image, inside)) if !inside.is_empty() => disc(&image).is_ok_and(|d| {
            let start = format!("{inside}/");
            d.files.iter().any(|f| f.path.starts_with(&start))
        }),
        _ => path.is_dir(),
    }
}

pub fn size(path: &Path) -> Result<u64> {
    match split(path) {
        Some((image, inside)) if !inside.is_empty() => {
            let d = disc(&image)?;
            let e = d.find(&inside).ok_or_else(|| missing(path))?;
            Ok(e.size as u64)
        }
        _ => Ok(std::fs::metadata(path)?.len()),
    }
}

/// When it, or the disc image it is in, was changed.
pub fn modified(path: &Path) -> Option<SystemTime> {
    let path = split(path).map_or_else(|| path.to_owned(), |(image, _)| image);
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// A part of a file, as much as there is of it.
pub fn read_part(path: &Path, at: u64, len: usize) -> Result<Vec<u8>> {
    if let Some((image, inside)) = split(path).filter(|s| !s.1.is_empty()) {
        let d = disc(&image)?;
        let e = d.find(&inside).ok_or_else(|| missing(path))?;
        return d.read_part(e, at, len);
    }
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(at))?;
    let mut out = Vec::new();
    f.take(len as u64).read_to_end(&mut out)?;
    Ok(out)
}

pub fn read(path: &Path) -> Result<Vec<u8>> {
    read_part(path, 0, usize::MAX)
}

/// What is in a folder or a disc image: folders first, then by name.
pub fn list(path: &Path) -> Result<Vec<Item>> {
    let mut out: Vec<Item> = Vec::new();
    if let Some((image, inside)) = split(path) {
        let d = disc(&image)?;
        let start = match inside.as_str() {
            "" => String::new(),
            i => format!("{i}/"),
        };
        for f in &d.files {
            let Some(rest) = f.path.strip_prefix(&start) else {
                continue;
            };
            let (name, is_folder) = match rest.split_once('/') {
                Some((folder, _)) => (folder, true),
                None => (rest, false),
            };
            if !is_folder || !out.iter().any(|i| i.is_folder && i.name == name) {
                out.push(Item {
                    name: name.to_owned(),
                    is_folder,
                    size: if is_folder { 0 } else { f.size as u64 },
                });
            }
        }
        if out.is_empty() {
            return Err(missing(path));
        }
    } else {
        for item in std::fs::read_dir(path)? {
            let item = item?;
            // One that cannot be looked at is as good as not there.
            let Ok(meta) = std::fs::metadata(item.path()) else {
                continue;
            };
            out.push(Item {
                name: item.file_name().to_string_lossy().into_owned(),
                is_folder: meta.is_dir(),
                size: if meta.is_dir() { 0 } else { meta.len() },
            });
        }
    }
    out.sort_by_cached_key(|i| (!i.is_folder, i.name.to_lowercase()));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{disc::sample, fixture::Folder};

    #[test]
    fn a_disc_is_a_folder() {
        let dir = Folder::new("store");
        let iso = dir.0.join("Game.ISO");
        let files = [
            ("SYSTEM.CNF", b"BOOT".to_vec()),
            ("RUN/SP/M51.ZDB", vec![1, 2, 3]),
            ("RUN/A.ZAR", vec![4]),
        ];
        std::fs::write(&iso, sample::disc(&files)).unwrap();
        let names =
            |p: &Path| -> Vec<String> { list(p).unwrap().into_iter().map(|i| i.name).collect() };
        assert_eq!(names(&iso), ["RUN", "SYSTEM.CNF"]);
        assert_eq!(names(&iso.join("run")), ["SP", "A.ZAR"]);
        let map = iso.join("RUN").join("SP").join("M51.ZDB");
        assert!(is_file(&map) && !is_folder(&map) && is_folder(map.parent().unwrap()));
        assert!(!is_folder(&iso) && !is_file(&iso.join("RUN/B.ZAR")));
        assert_eq!(
            (read(&map).unwrap(), size(&map).unwrap()),
            (vec![1, 2, 3], 3)
        );
        assert_eq!(read_part(&map, 1, 1).unwrap(), [2]);
        assert!(list(&iso.join("NONE")).is_err() && read(&iso.join("NONE")).is_err());
        assert!(modified(&map).is_some());
        assert!(names(&dir.0).contains(&"Game.ISO".to_owned()));
        assert_eq!(read_part(&iso, 16 * 2048 + 1, 5).unwrap(), b"CD001");
    }
}
