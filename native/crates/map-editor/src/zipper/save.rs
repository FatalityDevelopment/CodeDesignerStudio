//! Writing an edited package: into its archive or a copy of it, into its loose files, or as a memory card pack, which
//! the game loads instead of its own files.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use crate::{
    Res,
    bytes::{align, put, put_u32, to_latin1},
    safe_file,
};

use super::{package::Package, zdb::Archive};

/// Writes the files called `names`; `to` is another archive, or folder, than the package's own. Returns the paths.
pub fn write(p: &Package, names: &[String], to: Option<&Path>) -> Res<Vec<PathBuf>> {
    if p.is_zdb {
        // From the file as it is now, so that what is not edited stays as it is.
        let read = std::fs::read(&p.source)
            .map_err(|e| format!("{} cannot be read: {e}", p.source.display()))?;
        let mut archive = Archive::parse(&read)?;
        for name in names {
            let f = p.file(name)?;
            let at = archive
                .position(&f.path)
                .ok_or_else(|| format!("{} is no longer in the archive.", f.path))?;
            archive.replace(at, f.data.clone())?;
        }
        let to = to.unwrap_or(&p.source);
        safe_file::write(to, &archive.to_bytes(), true)?;
        return Ok(vec![to.to_owned()]);
    }
    let dir = to.unwrap_or(&p.source);
    names
        .iter()
        .map(|name| {
            let f = p.file(name)?;
            let path = dir.join(&f.name);
            safe_file::write(&path, &f.data, true)?;
            Ok(path)
        })
        .collect()
}

/// The path a file has in the game: its own in an archive; for a loose one, from the disc's `RUN` folder when it is in
/// one, else in the folder of the map it is named for.
fn game_path(p: &Package, path: &str, name: &str) -> String {
    if p.is_zdb {
        return path.to_owned();
    }
    let path = path.replace('/', "\\");
    if let Some(at) = path.to_uppercase().rfind("\\RUN\\") {
        return path[at + 1..].to_owned();
    }
    let folder = p.source.file_name().unwrap_or_default();
    format!(
        "RUN\\MP\\{}\\{name}",
        folder.to_string_lossy().to_uppercase()
    )
}

/// Writes a memory card pack `<NAME>.CDB` with the files called `names` into `dir`, and into `card`, a folder that is
/// a memory card, when given. Returns the paths.
pub fn write_pack(
    p: &Package,
    names: &[String],
    name: &str,
    dir: &Path,
    card: Option<&Path>,
) -> Res<Vec<PathBuf>> {
    check_pack_name(name)?;
    let files = names
        .iter()
        .map(|n| {
            let f = p.file(n)?;
            Ok((game_path(p, &f.path, &f.name), f.data.clone()))
        })
        .collect::<Res<Vec<_>>>()?;
    write_files(files, name, dir, card)
}

/// What the game's loader wants of a pack's name.
pub fn check_pack_name(name: &str) -> Res<()> {
    let fits = (2..=7).contains(&name.len())
        && name.starts_with(['m', 'M'])
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    if !fits {
        return Err(
            "A pack's name starts with m and has at most 7 letters and digits, as the game's loader wants it."
                .into(),
        );
    }
    Ok(())
}

/// Writes files, each with its path in the game, as a pack; see [`write_pack`].
pub fn write_files(
    files: Vec<(String, Arc<[u8]>)>,
    name: &str,
    dir: &Path,
    card: Option<&Path>,
) -> Res<Vec<PathBuf>> {
    check_pack_name(name)?;
    let pack = memory_card_pack(files.iter().map(|(n, d)| (n.as_str(), &**d)))?;
    let name = name.to_uppercase();
    let mut to = vec![dir.join(format!("{name}.CDB"))];
    if let Some(card) = card {
        if !card.is_dir() {
            return Err(format!("{} is not a folder memory card.", card.display()));
        }
        to.push(
            card.join(format!("BASCUS-97275{name}"))
                .join(format!("{name}.CDB")),
        );
    }
    for path in &to {
        safe_file::write(path, &pack, false)?;
    }
    Ok(to)
}

/// A `.CDB` with these files, each its path in the game.
pub fn memory_card_pack<'a>(
    files: impl ExactSizeIterator<Item = (&'a str, &'a [u8])>,
) -> Res<Vec<u8>> {
    const FIRST: usize = 0xA0;
    const ENTRY: usize = 0x70;
    const SECTOR: usize = 0x800;
    let mut out = vec![0; align(FIRST + ENTRY * files.len(), SECTOR)];
    for (at, v) in [
        (0, 0x110),
        (4, 1),
        (0xC, 2),
        (0x98, files.len()),
        (0x9C, ENTRY),
    ] {
        put_u32(&mut out, at, v as u32);
    }
    for (i, (name, data)) in files.enumerate() {
        let name = to_latin1(name);
        if name.len() >= 0x40 {
            return Err(format!(
                "{} is too long a path for a pack.",
                String::from_utf8_lossy(&name)
            ));
        }
        let (at, offset) = (FIRST + ENTRY * i, out.len());
        put_u32(&mut out, at, ENTRY as u32);
        put(&mut out, at + 4, &name);
        put_u32(&mut out, at + 0x44, offset as u32);
        put_u32(&mut out, at + 0x48, data.len() as u32);
        out.extend_from_slice(data);
        out.resize(align(out.len(), SECTOR), 0);
    }
    Ok(out)
}
