//! The packs Studio ships with, built into the program (`build.rs` lists the files of `packs/`), so that the one
//! exe a release has is all there is to download. Packs are read from a folder, so they are unpacked to
//! `%LOCALAPPDATA%\CodeDesignerStudio\packs` the first time, and made what this Studio ships each time it starts.
//! A checkout's own `packs/`, or a `packs` folder beside the program, is used instead (`packs::repository_packs`).
//!
//! Studio writes one kind of file there itself: a console's compatibility list. One changed on this PC is kept.

use std::{
    io,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde_json::{Map, Value};

use crate::base::safe_file;

/// Each file's path below `packs/`, with `/`, and its content.
type Files = [(&'static str, &'static [u8])];

include!(concat!(env!("OUT_DIR"), "/shipped_packs.rs"));

/// The SHA-1 each compatibility list was unpacked with: one that differs from it was changed here.
const RECORD: &str = ".shipped.json";
const COMPATIBILITY: &str = "/compatibility.json";
const MANIFESTS: [&str; 2] = ["console.json", "extension.json"];

/// Where the packs were unpacked, once they were asked for, and why they could not be.
static FOLDER: OnceLock<(PathBuf, Option<String>)> = OnceLock::new();

/// The folder the packs are in, unpacked when first asked for.
pub fn folder() -> &'static Path {
    let (dir, _) = FOLDER.get_or_init(|| {
        let dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("CodeDesignerStudio")
            .join("packs");
        let problem = unpack(FILES, &dir)
            .err()
            .map(|e| format!("Unpacking the console packs to {}: {e}", dir.display()));
        (dir, problem)
    });
    dir
}

/// Why the packs in use could not all be unpacked.
pub fn problem() -> Option<&'static str> {
    FOLDER.get()?.1.as_deref()
}

/// Makes `dir` hold `files`: writes those that differ, and takes packs no longer shipped off the list.
fn unpack(files: &Files, dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let record = dir.join(RECORD);
    let before: Map<String, Value> = std::fs::read(&record)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut after = before.clone();
    for (name, bytes) in files {
        let path = dir.join(name);
        let there = std::fs::read(&path).ok();
        if name.ends_with(COMPATIBILITY) {
            let unpacked = before.get(*name).and_then(Value::as_str);
            if let Some(there) = &there
                && there != bytes
                && unpacked != Some(sha1(there).as_str())
            {
                continue;
            }
            after.insert((*name).to_owned(), sha1(bytes).into());
        }
        if there.as_deref() != Some(*bytes) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            safe_file::write_quick(&path, bytes)?;
        }
    }
    // Without its manifest a folder is no pack; a compatibility list made in it stays.
    for pack in std::fs::read_dir(dir)?.flatten() {
        let id = pack.file_name();
        for manifest in MANIFESTS {
            let name = format!("{}/{manifest}", id.to_string_lossy());
            if !files.iter().any(|(f, _)| *f == name) && dir.join(&name).is_file() {
                std::fs::remove_file(dir.join(&name))?;
            }
        }
    }
    if after != before {
        safe_file::write_quick(&record, Value::Object(after).to_string().as_bytes())?;
    }
    Ok(())
}

fn sha1(bytes: &[u8]) -> String {
    sha1_smol::Sha1::from(bytes).digest().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_every_pack_whole() {
        let packs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packs");
        let mut manifests = 0;
        for pack in std::fs::read_dir(packs).unwrap().flatten() {
            let id = pack.file_name().to_string_lossy().into_owned();
            let names: Vec<&str> = MANIFESTS
                .into_iter()
                .filter(|m| pack.path().join(m).is_file())
                .collect();
            assert_eq!(names.len(), 1, "{id}");
            manifests += 1;
            let name = format!("{id}/{}", names[0]);
            assert!(FILES.iter().any(|(f, _)| *f == name), "{name}");
        }
        assert!(manifests >= 11);
        for name in [
            "ps2/knowledge/games.json",
            "ps2/art/dualshock2.webp",
            "xbox/covers.json",
        ] {
            assert!(FILES.iter().any(|(f, _)| *f == name), "{name}");
        }
        assert!(FILES.iter().all(|(f, _)| !f.contains("/scripts/")));
    }

    #[test]
    fn unpacks_and_keeps_the_compatibility_changed_here() {
        let dir = std::env::temp_dir().join(format!("studio-shipped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
        let old: &Files = &[
            ("a/console.json", b"1"),
            ("a/compatibility.json", b"list 1"),
            ("b/console.json", b"1"),
            ("b/compatibility.json", b"list 1"),
            ("gone/extension.json", b"1"),
        ];
        unpack(old, &dir).unwrap();
        assert_eq!(read("a/console.json").as_deref(), Some("1"));
        // Tested here: b's list, and one for the pack that goes.
        std::fs::write(dir.join("b/compatibility.json"), "mine").unwrap();
        std::fs::write(dir.join("gone/compatibility.json"), "mine").unwrap();
        // A file someone broke is put right.
        std::fs::write(dir.join("b/console.json"), "broken").unwrap();
        unpack(old, &dir).unwrap();
        assert_eq!(read("b/console.json").as_deref(), Some("1"));
        assert_eq!(read("b/compatibility.json").as_deref(), Some("mine"));
        // A newer Studio.
        let new: &Files = &[
            ("a/console.json", b"2"),
            ("a/compatibility.json", b"list 2"),
            ("b/console.json", b"2"),
            ("b/compatibility.json", b"list 2"),
        ];
        for _ in 0..2 {
            unpack(new, &dir).unwrap();
            assert_eq!(read("a/console.json").as_deref(), Some("2"));
            assert_eq!(read("a/compatibility.json").as_deref(), Some("list 2"));
            assert_eq!(read("b/compatibility.json").as_deref(), Some("mine"));
            assert_eq!(read("gone/extension.json"), None);
            assert_eq!(read("gone/compatibility.json").as_deref(), Some("mine"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
