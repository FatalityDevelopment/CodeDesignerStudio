//! Snapshots kept on disk (`web/src/contrib/console/snapshotStore.ts`), as Code Designer's snapshot manager kept
//! them: a folder per snapshot under the game's snapshots folder (`snapshots/<serial>/` in the open folder, or in
//! Studio's own folder with none open), holding each memory space as a .bin, the screen as screenshot.png, the
//! emulator's save state of the whole machine when it can write one, and snapshot.json:
//!
//!   { "name": "Before the boss", "notes": "", "taken": 1764600000000, "frame": 12345,
//!     "game": { "console": "ps2", "serial": "SCUS-97275", "title": "SOCOM II" }, "emulator": "Ps2Emulator 0.1.0",
//!     "regions": [{ "space": "ee-ram", "address": 0, "length": 33554432, "file": "ee-ram.bin" }],
//!     "screenshot": "screenshot.png", "state": "machine.state" }
//!
//! They outlast the emulator: they can be compared (Memory Diff), put back into memory, and read for an address's
//! history across every one of them.

use std::{
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::{Value, json};

use super::cdp::{self, Cdp, pb};

const INFO: &str = "snapshot.json";
const STATE_FILE: &str = "machine.state";
/// Bytes read or written per request.
const CHUNK: u64 = 8 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Region {
    pub space: String,
    pub address: u64,
    pub length: u64,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Its folder.
    pub dir: PathBuf,
    pub name: String,
    pub notes: Option<String>,
    /// Milliseconds since 1970.
    pub taken: u64,
    pub frame: Option<u64>,
    pub game: Option<Value>,
    pub emulator: Option<String>,
    pub regions: Vec<Region>,
    pub screenshot: Option<String>,
    pub state: Option<String>,
}

fn base_name(s: &str) -> String {
    Path::new(s)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn parse(dir: &Path, text: &str) -> Result<Snapshot, String> {
    let raw: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let s = |k: &str| {
        raw.get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    let regions = raw
        .get("regions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| {
            Some(Region {
                space: r.get("space")?.as_str()?.to_owned(),
                address: r.get("address").and_then(Value::as_u64).unwrap_or(0),
                length: r.get("length").and_then(Value::as_u64).unwrap_or(0),
                file: base_name(r.get("file")?.as_str()?),
            })
        })
        .collect();
    Ok(Snapshot {
        dir: dir.to_owned(),
        name: s("name").unwrap_or_else(|| base_name(&dir.display().to_string())),
        notes: s("notes"),
        taken: raw.get("taken").and_then(Value::as_u64).unwrap_or(0),
        frame: raw.get("frame").and_then(Value::as_u64),
        game: raw.get("game").filter(|g| g.is_object()).cloned(),
        emulator: s("emulator"),
        regions,
        screenshot: s("screenshot").map(|f| base_name(&f)),
        state: s("state").map(|f| base_name(&f)),
    })
}

fn info(s: &Snapshot) -> String {
    let mut o = serde_json::Map::new();
    o.insert("name".into(), s.name.clone().into());
    if let Some(n) = &s.notes {
        o.insert("notes".into(), n.clone().into());
    }
    o.insert("taken".into(), s.taken.into());
    if let Some(f) = s.frame {
        o.insert("frame".into(), f.into());
    }
    if let Some(g) = &s.game {
        o.insert("game".into(), g.clone());
    }
    if let Some(e) = &s.emulator {
        o.insert("emulator".into(), e.clone().into());
    }
    o.insert(
        "regions".into(),
        s.regions
            .iter()
            .map(|r| json!({ "space": r.space, "address": r.address, "length": r.length, "file": r.file }))
            .collect::<Vec<_>>()
            .into(),
    );
    if let Some(sh) = &s.screenshot {
        o.insert("screenshot".into(), sh.clone().into());
    }
    if let Some(st) = &s.state {
        o.insert("state".into(), st.clone().into());
    }
    format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(o)).unwrap_or_default()
    )
}

/// Where snapshots are kept: `snapshots/` in the open folder, else in Studio's folder.
pub fn root(open_folder: Option<&Path>) -> PathBuf {
    match open_folder {
        Some(f) => f.join("snapshots"),
        None => PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
            .join("CodeDesignerStudio")
            .join("snapshots"),
    }
}

/// A game's folder: its serial made safe for a folder name, or "no-game".
pub fn game_folder(root: &Path, serial: Option<&str>) -> PathBuf {
    match serial.filter(|s| !s.is_empty()) {
        Some(s) => root.join(
            s.to_uppercase()
                .replace('_', "-")
                .replace('.', "")
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect::<String>(),
        ),
        None => root.join("no-game"),
    }
}

/// A game's snapshots, newest first.
pub fn list(folder: &Path) -> Vec<Snapshot> {
    let mut out: Vec<Snapshot> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path().join(INFO)).ok()?;
            parse(&e.path(), &text).ok()
        })
        .collect();
    out.sort_by_key(|s| std::cmp::Reverse(s.taken));
    out
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// "2026-12-14 23-05-09 Before the boss": when, then the name made safe.
pub fn folder_name(taken: u64, name: &str) -> String {
    let stamp = local_stamp(taken).replace(':', "-");
    let safe: String = name
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 {
                '_'
            } else {
                c
            }
        })
        .collect();
    format!("{stamp} {}", safe.trim())
        .trim()
        .chars()
        .take(100)
        .collect()
}

/// A time as the local "YYYY-MM-DD HH:MM:SS".
pub fn local_stamp(ms: u64) -> String {
    // UTC offset from the system, so stamps read as the clock on the wall.
    let offset = crate::platform::output::local_offset_seconds();
    let secs = (ms / 1000) as i64 + offset;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// The memory spaces a snapshot can hold: memory (not I/O, not a CPU's bus), at most 64 MiB each.
pub fn snapshot_spaces(d: &pb::TargetDescription) -> Vec<pb::MemorySpace> {
    d.spaces
        .iter()
        .filter(|s| {
            s.size > 0
                && s.size <= 64 << 20
                && s.kind != pb::SpaceKind::CpuBus as i32
                && s.kind != pb::SpaceKind::Io as i32
        })
        .cloned()
        .collect()
}

/// The spaces snapshotted unless chosen otherwise: the CPUs' RAM and scratchpad.
pub fn default_spaces(d: &pb::TargetDescription) -> Vec<String> {
    let ids: Vec<String> = snapshot_spaces(d).into_iter().map(|s| s.id).collect();
    let main = super::target::main_memory(d).map(|s| s.id.as_str());
    let preferred: Vec<String> = main
        .into_iter()
        .chain(["scratchpad", "iop-ram"])
        .filter(|id| ids.iter().any(|i| i == id))
        .map(str::to_owned)
        .collect();
    if preferred.is_empty() {
        ids.into_iter().take(1).collect()
    } else {
        preferred
    }
}

async fn read_space(cdp: &Cdp, space: &str, size: u64) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(size as usize);
    let mut at = 0;
    while at < size {
        let length = CHUNK.min(size - at);
        let reply = cdp
            .memory_client()
            .read(pb::ReadMemoryRequest {
                range: Some(pb::AddressRange {
                    space: space.into(),
                    address: at,
                    length,
                }),
                peek: true,
            })
            .await
            .map_err(|s| cdp::describe(&s))?
            .into_inner();
        let mut data = reply.data;
        data.resize(length as usize, 0);
        out.extend(data);
        at += length;
    }
    Ok(out)
}

/// The screen as a PNG, at the size the console draws it, and its frame number.
pub async fn screenshot_png(cdp: &Cdp) -> Option<(Vec<u8>, u64)> {
    let ask = |format: pb::ImageFormat| {
        let cdp = cdp.clone();
        async move {
            cdp.media_client()
                .screenshot(pb::ScreenshotRequest {
                    screen: String::new(),
                    format: format as i32,
                })
                .await
                .map(|r| r.into_inner())
        }
    };
    let shot = match ask(pb::ImageFormat::Png).await {
        Ok(s) if !s.data.is_empty() => s,
        _ => ask(pb::ImageFormat::Rgba8).await.ok()?,
    };
    if shot.format == pb::ImageFormat::Png as i32 {
        return Some((shot.data, shot.frame));
    }
    let (w, h) = (shot.width, shot.height);
    if w == 0 || h == 0 || shot.data.len() < (w * h * 4) as usize {
        return None;
    }
    let mut rgba = shot.data;
    rgba.truncate((w * h * 4) as usize);
    // The PS2's alpha is not the screen's: show every pixel.
    for px in rgba.chunks_mut(4) {
        px[3] = 255;
    }
    let image = image::RgbaImage::from_raw(w, h, rgba)?;
    let mut png = Vec::new();
    image
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .ok()?;
    Some((png, shot.frame))
}

/// What taking a snapshot needs to know of the running game.
pub struct TakeRequest {
    pub folder: PathBuf,
    pub name: String,
    /// Space id and size.
    pub spaces: Vec<(String, u64)>,
    pub game: Value,
    pub emulator: Option<String>,
    pub save_state: bool,
}

/// Reads the chosen spaces (and the screen, and the machine's state) and saves them as a snapshot.
pub async fn take(cdp: Cdp, req: TakeRequest) -> Result<Snapshot, String> {
    if req.spaces.is_empty() {
        return Err("Choose what memory to keep.".into());
    }
    let taken = now_ms();
    let dir = req.folder.join(folder_name(taken, &req.name));
    std::fs::create_dir_all(&req.folder).map_err(|e| e.to_string())?;
    // Its own new folder: a snapshot that fails takes it away again, and never another's.
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let result = take_into(cdp, req, taken, &dir).await;
    if result.is_err() {
        // Without its snapshot.json no view would ever list the memory already written.
        let _ = std::fs::remove_dir_all(&dir);
    }
    result
}

async fn take_into(cdp: Cdp, req: TakeRequest, taken: u64, dir: &Path) -> Result<Snapshot, String> {
    let mut regions = Vec::new();
    for (space, size) in &req.spaces {
        let bytes = read_space(&cdp, space, *size).await?;
        let file = format!(
            "{}.bin",
            space
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                    c
                } else {
                    '_'
                })
                .collect::<String>()
        );
        std::fs::write(dir.join(&file), &bytes).map_err(|e| e.to_string())?;
        regions.push(Region {
            space: space.clone(),
            address: 0,
            length: *size,
            file,
        });
    }
    // The whole machine, written by the emulator itself (it runs on this machine).
    let mut state = None;
    if req.save_state {
        let path = dir.join(STATE_FILE);
        if cdp
            .state_client()
            .save(pb::SaveStateRequest {
                target: Some(pb::save_state_request::Target::Path(
                    path.display().to_string(),
                )),
                with_screenshot: false,
            })
            .await
            .is_ok()
        {
            state = Some(STATE_FILE.to_owned());
        } else {
            let _ = std::fs::remove_file(&path);
        }
    }
    let mut screenshot = None;
    let mut frame = None;
    if let Some((png, f)) = screenshot_png(&cdp).await
        && std::fs::write(dir.join("screenshot.png"), png).is_ok()
    {
        screenshot = Some("screenshot.png".to_owned());
        frame = Some(f);
    }
    let s = Snapshot {
        dir: dir.to_owned(),
        name: req.name,
        notes: None,
        taken,
        frame,
        game: Some(req.game),
        emulator: req.emulator,
        regions,
        screenshot,
        state,
    };
    std::fs::write(dir.join(INFO), info(&s)).map_err(|e| e.to_string())?;
    Ok(s)
}

/// Changes a snapshot's name and notes.
pub fn update(s: &Snapshot, name: String, notes: Option<String>) -> Result<Snapshot, String> {
    let next = Snapshot {
        name,
        notes: notes.filter(|n| !n.trim().is_empty()),
        ..s.clone()
    };
    crate::base::safe_file::write(&s.dir.join(INFO), info(&next).as_bytes())
        .map_err(|e| e.to_string())?;
    Ok(next)
}

pub fn delete(s: &Snapshot) -> Result<(), String> {
    std::fs::remove_dir_all(&s.dir).map_err(|e| e.to_string())
}

/// Puts a snapshot back: its machine state where it has one and the emulator loads states, else its memory (the
/// spaces it has that the emulator has, and can write). The bytes put back.
pub async fn restore(
    cdp: Cdp,
    s: Snapshot,
    load_state: bool,
    writable: Vec<String>,
) -> Result<String, String> {
    if load_state && let Some(state) = &s.state {
        let path = s.dir.join(state);
        cdp.state_client()
            .load(pb::LoadStateRequest {
                source: Some(pb::load_state_request::Source::Path(
                    path.display().to_string(),
                )),
            })
            .await
            .map_err(|e| cdp::describe(&e))?;
        return Ok(format!("Loaded the machine state of \"{}\".", s.name));
    }
    let mut written = 0u64;
    for r in &s.regions {
        if !writable.contains(&r.space) {
            continue;
        }
        let bytes = std::fs::read(s.dir.join(&r.file)).map_err(|e| e.to_string())?;
        let length = (bytes.len() as u64).min(r.length);
        let mut at = 0;
        while at < length {
            let end = (at + CHUNK).min(length);
            cdp.memory_client()
                .write(pb::WriteMemoryRequest {
                    address: Some(pb::Address {
                        space: r.space.clone(),
                        address: r.address + at,
                    }),
                    data: bytes[at as usize..end as usize].to_vec(),
                })
                .await
                .map_err(|e| cdp::describe(&e))?;
            written += end - at;
            at = end;
        }
    }
    Ok(format!(
        "Put {} MB of \"{}\" back into memory. Without a machine state the game may not resume from it.",
        written / (1 << 20),
        s.name
    ))
}

/// The bytes at an address of a memory space in each snapshot that holds it, oldest first.
pub fn address_history(
    snapshots: &[Snapshot],
    space: &str,
    address: u64,
    length: u64,
) -> Vec<(Snapshot, Vec<u8>)> {
    let mut sorted: Vec<&Snapshot> = snapshots.iter().collect();
    sorted.sort_by_key(|s| s.taken);
    sorted
        .into_iter()
        .filter_map(|s| {
            let r = s.regions.iter().find(|r| {
                r.space == space && address >= r.address && address + length <= r.address + r.length
            })?;
            let mut f = std::fs::File::open(s.dir.join(&r.file)).ok()?;
            f.seek(SeekFrom::Start(address - r.address)).ok()?;
            let mut data = vec![0; length as usize];
            f.read_exact(&mut data).ok()?;
            Some((s.clone(), data))
        })
        .collect()
}

/// A snapshot's memory for a space, if it kept it.
pub fn region_bytes(s: &Snapshot, space: &str) -> Option<(u64, Vec<u8>)> {
    let r = s.regions.iter().find(|r| r.space == space)?;
    Some((r.address, std::fs::read(s.dir.join(&r.file)).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_snapshot_json_as_the_web_build() {
        let s = parse(
            Path::new("C:/s/2026 x"),
            r#"{"name":"Boss","taken":5,"frame":9,"regions":[{"space":"ee-ram","address":0,"length":16,"file":"sub/ee-ram.bin"}],"screenshot":"screenshot.png"}"#,
        )
        .unwrap();
        assert_eq!(s.name, "Boss");
        assert_eq!(s.regions[0].file, "ee-ram.bin");
        assert_eq!(s.frame, Some(9));
        let again = parse(Path::new("C:/s/2026 x"), &info(&s)).unwrap();
        assert_eq!(again, s);
        assert!(!info(&s).contains("notes"));
    }

    #[test]
    fn names_folders_by_time_and_serial() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_435), (2025, 12, 13));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert!(folder_name(0, "a/b").ends_with(" a_b"));
        let root = Path::new("C:/r");
        assert_eq!(
            game_folder(root, Some("SCUS_972.75")),
            root.join("SCUS-97275")
        );
        assert_eq!(game_folder(root, None), root.join("no-game"));
    }

    #[test]
    fn reads_an_address_across_snapshots_oldest_first() {
        let dir = std::env::temp_dir().join(format!("cds-snap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut snaps = Vec::new();
        for (taken, byte) in [(20u64, 2u8), (10, 1)] {
            let d = dir.join(taken.to_string());
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("ee-ram.bin"), [0, 0, 0, 0, byte, 0, 0, 0]).unwrap();
            snaps.push(Snapshot {
                dir: d,
                name: taken.to_string(),
                notes: None,
                taken,
                frame: None,
                game: None,
                emulator: None,
                regions: vec![Region {
                    space: "ee-ram".into(),
                    address: 0,
                    length: 8,
                    file: "ee-ram.bin".into(),
                }],
                screenshot: None,
                state: None,
            });
        }
        let h = address_history(&snaps, "ee-ram", 4, 4);
        assert_eq!(h.len(), 2);
        assert_eq!(h[0].1, [1, 0, 0, 0]);
        assert_eq!(h[1].1, [2, 0, 0, 0]);
        assert!(address_history(&snaps, "ee-ram", 6, 4).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
