//! A game's name and box cover (`web/src/platform/gameInfo.ts`, `gameCover.tsx`, and the server's `art.ts` and
//! `artFolder.ts`, as there is no server between now). The title and region come from the console pack's game list
//! by serial. The cover comes from your artwork folders for the console first (`console.artworkFolders`), then
//! PX86's game database, then the pack's cover source (the PS2's: the ps2-covers repository, by serial). Downloads
//! are kept in the same cache the web build uses (`%APPDATA%\CodeDesignerStudio\art`, named by the SHA-1 of what was
//! asked), so a cover seen once shows offline, and a miss is remembered for a day.

use std::{
    collections::HashMap,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, SystemTime},
};

use gpui_kit::{App, AsyncApp, Global, RenderImage};
use serde_json::{Value, json};

use crate::platform::configuration;

pub const ARTWORK_FOLDERS: &str = "console.artworkFolders";

const MAX_BYTES: u64 = 8 << 20;
const MISS: Duration = Duration::from_secs(24 * 3600);
const AGENT: &str = "CodeDesignerStudio";
const GAME_DB: &str = "http://gamedb.fatalitygaming.net:86/";
const IMAGE_TYPES: [(&str, &str); 4] = [
    ("jpg", "image/jpeg"),
    ("png", "image/png"),
    ("webp", "image/webp"),
    ("gif", "image/gif"),
];

// ── Serials and the game list ────────────────────────────────────────────────

/// "slus_202.65" and "SLUS20265" as "SLUS-20265"; other serials upper-cased.
pub fn normalize_serial(serial: &str) -> String {
    let s = serial.trim().to_uppercase();
    let letters: String = s.chars().take_while(|c| c.is_ascii_uppercase()).collect();
    let rest = s[letters.len()..].trim_start_matches(['-', '_', ' ']);
    let digits: String = rest.chars().filter(|c| *c != '.').collect();
    let dots = rest.matches('.').count();
    let shaped = (3..=5).contains(&letters.len())
        && dots <= 1
        && (5..=6).contains(&digits.len())
        && digits.chars().all(|c| c.is_ascii_digit())
        && rest.find('.').is_none_or(|i| i == 3);
    if shaped {
        format!("{letters}-{digits}")
    } else {
        s
    }
}

/// A game in its console's list: title and region ("NTSC-U").
#[derive(Clone, Debug, PartialEq)]
pub struct KnownGame {
    pub title: String,
    pub region: String,
}

/// A console's game list (the file its pack's `console.gameList` names), indexed by serial, read once per console.
fn games(system: &str) -> &'static HashMap<String, KnownGame> {
    static LISTS: OnceLock<std::sync::Mutex<HashMap<String, &'static HashMap<String, KnownGame>>>> =
        OnceLock::new();
    let lists = LISTS.get_or_init(Default::default);
    if let Some(index) = lists.lock().unwrap().get(system) {
        return index;
    }
    let index: &'static HashMap<String, KnownGame> = Box::leak(Box::new(read_games(system)));
    lists.lock().unwrap().insert(system.to_owned(), index);
    index
}

fn read_games(system: &str) -> HashMap<String, KnownGame> {
    {
        let Some(pack) = crate::contrib::packs::for_console(system) else {
            return HashMap::new();
        };
        let Some(bytes) = pack.manifest["console"]["gameList"]
            .as_str()
            .and_then(|file| crate::contrib::packs::read_file(&pack, file))
        else {
            return HashMap::new();
        };
        let data: Value = serde_json::from_slice(&bytes).unwrap_or_default();
        let fields: Vec<&str> = data["fields"]
            .as_array()
            .map(|f| f.iter().filter_map(Value::as_str).collect())
            .unwrap_or_else(|| vec!["serial", "title", "region"]);
        let at = |name: &str| fields.iter().position(|f| *f == name);
        let (serial, title, region) = (at("serial"), at("title"), at("region"));
        let text = |row: &Value, i: Option<usize>| {
            i.and_then(|i| row[i].as_str()).unwrap_or("").to_owned()
        };
        data["games"]
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| {
                        let s = text(row, serial);
                        let t = text(row, title);
                        (!s.is_empty() && !t.is_empty()).then(|| {
                            (
                                normalize_serial(&s),
                                KnownGame {
                                    title: t,
                                    region: text(row, region),
                                },
                            )
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Every game in a console's list: (normalized serial, title and region).
pub fn game_list(system: &str) -> Vec<(String, KnownGame)> {
    if system.is_empty() {
        return Vec::new();
    }
    games(system)
        .iter()
        .map(|(s, g)| (s.clone(), g.clone()))
        .collect()
}

/// A game by serial from its console's list, in its installed pack.
pub fn known_game(system: &str, serial: &str) -> Option<&'static KnownGame> {
    if system.is_empty() || serial.trim().is_empty() {
        return None;
    }
    games(system).get(&normalize_serial(serial))
}

// ── Where a cover can come from ──────────────────────────────────────────────

/// The game a cover is wanted for.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Game {
    pub system: String,
    pub serial: String,
    pub title: String,
    /// The game's file: its name finds it in an artwork folder named as No-Intro names games.
    pub file: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Source {
    Folder(PathBuf),
    GameDb {
        console: String,
        serial: String,
        title: String,
    },
    Url(String),
}

/// The pack's word on a console: its game database name and cover URL template.
fn pack_console(system: &str) -> Option<(String, String)> {
    let pack = crate::contrib::packs::for_console(system)?;
    let console = &pack.manifest["console"];
    Some((
        console["gameDb"].as_str().unwrap_or("").to_owned(),
        console["covers"].as_str().unwrap_or("").to_owned(),
    ))
}

/// The serials a cover source has pictures for, and how many of a serial's first characters name its game (the rest
/// are its release: version, region). A pack names one (`console.coverIndex`) when its source keeps covers by release
/// (Xbox discs by XMID), as the web build's `CoverIndex`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CoverIndex {
    pub game: usize,
    pub serials: Vec<String>,
}

fn parse_cover_index(bytes: &[u8]) -> Option<CoverIndex> {
    let data: Value = serde_json::from_slice(bytes).ok()?;
    Some(CoverIndex {
        game: data["game"].as_u64().unwrap_or(0) as usize,
        serials: data["serials"]
            .as_array()?
            .iter()
            .filter_map(|s| s.as_str().map(str::to_owned))
            .collect(),
    })
}

/// A console's cover index, read from its pack once; None when the pack names none (or it does not read).
fn cover_index(system: &str) -> Option<&'static CoverIndex> {
    static INDEXES: OnceLock<std::sync::Mutex<HashMap<String, Option<&'static CoverIndex>>>> =
        OnceLock::new();
    let indexes = INDEXES.get_or_init(Default::default);
    if let Some(index) = indexes.lock().unwrap().get(system) {
        return *index;
    }
    let index = crate::contrib::packs::for_console(system).and_then(|pack| {
        let file = pack.manifest["console"]["coverIndex"].as_str()?;
        let bytes = crate::contrib::packs::read_file(&pack, file)?;
        parse_cover_index(&bytes).map(|i| &*Box::leak(Box::new(i)))
    });
    indexes.lock().unwrap().insert(system.to_owned(), index);
    index
}

/// The serial of the cover to show for `serial` from a source with `index`: its own when the source has it, else
/// another release of the same game, one for the same region (the serial's last character) first. None when the
/// source has none of the game.
pub fn cover_serial_in(index: &CoverIndex, serial: &str) -> Option<String> {
    if index.serials.iter().any(|s| s == serial) {
        return Some(serial.to_owned());
    }
    let game: String = serial.chars().take(index.game).collect();
    let releases: Vec<&String> = index
        .serials
        .iter()
        .filter(|s| s.chars().take(index.game).collect::<String>() == game)
        .collect();
    releases
        .iter()
        .find(|s| s.chars().last() == serial.chars().last())
        .or(releases.first())
        .map(|s| (*s).clone())
}

/// The pack's cover URL for a game (through its cover index when it has one); None when the source has no cover.
fn pack_cover_url(system: &str, covers: &str, serial: &str) -> Option<String> {
    if covers.is_empty() || serial.is_empty() {
        return None;
    }
    let pack = crate::contrib::packs::for_console(system);
    let indexed = pack
        .as_ref()
        .is_some_and(|p| p.manifest["console"]["coverIndex"].as_str().is_some());
    let cover = if indexed {
        cover_serial_in(cover_index(system)?, serial)?
    } else {
        serial.to_owned()
    };
    Some(cover_url(covers, &cover))
}

/// The game's box cover as a public https link a picture can be fetched from by anyone (Discord's presence shows it
/// by link): the console pack's cover source, as the web build's `publicCover`.
pub fn public_cover(system: &str, serial: &str) -> Option<String> {
    if serial.trim().is_empty() {
        return None;
    }
    let (_, covers) = pack_console(system)?;
    let url = pack_cover_url(system, &covers, &normalize_serial(serial))?;
    // Discord takes image links of up to 256 characters.
    (url.starts_with("https://") && url.len() <= 256).then_some(url)
}

/// A cover source's URL for `serial`: {serial} is the serial, {serial:N} its first N characters.
fn cover_url(template: &str, serial: &str) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find("{serial") {
        out.push_str(&rest[..i]);
        let tail = &rest[i + "{serial".len()..];
        let Some(end) = tail.find('}') else {
            out.push_str(&rest[i..]);
            return out;
        };
        let n = tail[..end]
            .strip_prefix(':')
            .and_then(|n| n.parse::<usize>().ok());
        let part: String = match n {
            Some(n) => serial.chars().take(n).collect(),
            None => serial.to_owned(),
        };
        out.push_str(&encode_component(&part));
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// As `encodeURIComponent`.
fn encode_component(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Your artwork folders for a console (the `console.artworkFolders` rows naming it), in order.
fn artwork_folders(cx: &App, system: &str) -> Vec<PathBuf> {
    configuration::get(cx, ARTWORK_FOLDERS)
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter(|r| {
                    r["console"]
                        .as_str()
                        .is_some_and(|c| c.trim().eq_ignore_ascii_case(system))
                })
                .filter_map(|r| r["folder"].as_str().map(str::trim))
                .filter(|f| !f.is_empty())
                .map(PathBuf::from)
                .collect()
        })
        .unwrap_or_default()
}

/// Where the cover may come from, best first.
fn sources(cx: &App, game: &Game) -> Vec<Source> {
    let serial = if game.serial.trim().is_empty() {
        String::new()
    } else {
        normalize_serial(&game.serial)
    };
    let mut out = Vec::new();
    if !serial.is_empty() || !game.title.trim().is_empty() || !game.file.trim().is_empty() {
        out.extend(
            artwork_folders(cx, &game.system)
                .into_iter()
                .map(Source::Folder),
        );
    }
    let Some((game_db, covers)) = pack_console(&game.system) else {
        return out;
    };
    if serial.is_empty() {
        return out;
    }
    if !game_db.is_empty() {
        out.push(Source::GameDb {
            console: game_db.to_uppercase(),
            serial: serial.clone(),
            title: game.title.split_whitespace().collect::<Vec<_>>().join(" "),
        });
    }
    if let Some(url) = pack_cover_url(&game.system, &covers, &serial) {
        out.push(Source::Url(url));
    }
    out
}

// ── Artwork folders (`artFolder.ts`) ─────────────────────────────────────────

const REGIONS: [&str; 31] = [
    "USA",
    "Europe",
    "Japan",
    "World",
    "Australia",
    "Korea",
    "Asia",
    "Canada",
    "Brazil",
    "France",
    "Germany",
    "Spain",
    "Italy",
    "UK",
    "Netherlands",
    "Sweden",
    "Scandinavia",
    "Denmark",
    "Norway",
    "Finland",
    "Russia",
    "China",
    "Taiwan",
    "Hong-Kong",
    "Greece",
    "Poland",
    "Portugal",
    "Belgium",
    "Switzerland",
    "Austria",
    "Unknown",
];

/// Letters and digits, lower-case.
fn alnum(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn without_extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(i)
            if (2..=4).contains(&(name.len() - i - 1))
                && name[i + 1..].chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            &name[..i]
        }
        _ => name,
    }
}

/// A game name's title key and first region: "Mario Kart DS (USA) (En,Fr)" and "Mario-Kart-DS--USA---En-Fr-" are
/// both ("mariokartds", "usa"). A name without a region tag is all title.
fn name_key(name: &str) -> (String, String) {
    let dashed: String = without_extension(name)
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let lower = dashed.to_lowercase();
    let mut search = 0;
    while let Some(i) = lower[search..].find("--").map(|i| i + search) {
        let after = &lower[i + 2..];
        if let Some(region) = REGIONS.iter().find(|r| {
            let r = r.to_lowercase();
            after.starts_with(&r) && matches!(after[r.len()..].chars().next(), None | Some('-'))
        }) {
            return (alnum(&dashed[..i]), region.to_lowercase());
        }
        search = i + 1;
    }
    (alnum(&dashed), String::new())
}

#[derive(Clone, Debug)]
struct ArtFile {
    file: String,
    key: String,
    region: String,
    serial: String,
}

fn is_image_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    [".jpg", ".jpeg", ".png", ".webp", ".gif"]
        .iter()
        .any(|e| lower.ends_with(e))
}

fn index_art(files: &[String]) -> Vec<ArtFile> {
    files
        .iter()
        .filter(|f| is_image_name(f))
        .map(|file| {
            let (key, region) = name_key(file);
            ArtFile {
                file: file.clone(),
                key,
                region,
                serial: alnum(without_extension(file)),
            }
        })
        .collect()
}

/// Regions best first for a serial: a DS/GBA game code's last letter names its region.
fn region_order(serial: &str) -> Vec<&'static str> {
    let s = serial.trim().to_uppercase();
    let own = (s.len() == 4 && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| match s.chars().last() {
            Some('E') => Some("usa"),
            Some('P') => Some("europe"),
            Some('J') => Some("japan"),
            Some('K') => Some("korea"),
            Some('U') => Some("australia"),
            Some('D') => Some("germany"),
            Some('F') => Some("france"),
            Some('S') => Some("spain"),
            Some('I') => Some("italy"),
            _ => None,
        })
        .flatten();
    own.into_iter()
        .chain(["usa", "europe", "world", "japan"])
        .collect()
}

fn best<'a>(
    files: impl Iterator<Item = &'a ArtFile>,
    serial: &str,
    region: &str,
) -> Option<&'a ArtFile> {
    let mut order: Vec<&str> = Vec::new();
    if !region.is_empty() {
        order.push(region);
    }
    order.extend(region_order(serial));
    let rank = |f: &ArtFile| {
        order
            .iter()
            .position(|r| *r == f.region)
            .unwrap_or(order.len())
    };
    files.min_by(|a, b| {
        rank(a)
            .cmp(&rank(b))
            .then(a.file.len().cmp(&b.file.len()))
            .then(a.file.cmp(&b.file))
    })
}

/// The image in `art` for a game, by its file's name, serial or title.
fn match_art(art: &[ArtFile], game: &Game) -> Option<String> {
    let serial = &game.serial;
    let file_name = game.file.rsplit(['\\', '/']).next().unwrap_or("");
    if !file_name.is_empty() {
        let (key, region) = name_key(file_name);
        if !key.is_empty()
            && let Some(f) = best(art.iter().filter(|a| a.key == key), serial, &region)
        {
            return Some(f.file.clone());
        }
    }
    let s = alnum(serial);
    if s.len() >= 4
        && let Some(f) = art.iter().find(|a| a.serial == s)
    {
        return Some(f.file.clone());
    }
    let title = alnum(&game.title);
    if !title.is_empty()
        && let Some(f) = best(art.iter().filter(|a| a.key == title), serial, "")
    {
        return Some(f.file.clone());
    }
    // A header title cut short: the one game whose name it starts.
    if title.chars().count() >= 6 {
        let starting: Vec<&ArtFile> = art.iter().filter(|a| a.key.starts_with(&title)).collect();
        if let Some(first) = starting.first()
            && starting.iter().all(|a| a.key == first.key)
        {
            return best(starting.into_iter(), serial, "").map(|f| f.file.clone());
        }
    }
    None
}

fn from_folder(folder: &Path, game: &Game) -> Option<Vec<u8>> {
    let files: Vec<String> = std::fs::read_dir(folder)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    let file = match_art(&index_art(&files), game)?;
    std::fs::read(folder.join(file)).ok()
}

// ── Downloads and the cache (`art.ts`) ───────────────────────────────────────

fn cache_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("CodeDesignerStudio")
        .join("art")
}

fn key_of(text: &str) -> String {
    sha1_smol::Sha1::from(text).digest().to_string()
}

fn cached(key: &str) -> Option<Vec<u8>> {
    IMAGE_TYPES
        .iter()
        .find_map(|(ext, _)| std::fs::read(cache_dir().join(format!("{key}.{ext}"))).ok())
}

fn missed_recently(key: &str) -> bool {
    std::fs::metadata(cache_dir().join(format!("{key}.miss")))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < MISS)
}

fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(AGENT)
        .http_status_as_error(false)
        .build()
        .into()
}

enum Fetched {
    Image(Vec<u8>, &'static str),
    /// The source has no picture (remembered for a day).
    Missing,
    /// Offline or failing: try again next time.
    Failed,
}

fn read_image(mut response: ureq::http::Response<ureq::Body>) -> Fetched {
    let status = response.status().as_u16();
    let kind = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .map(|v| v.trim().to_lowercase())
        .unwrap_or_default();
    let ext = IMAGE_TYPES
        .iter()
        .find(|(_, t)| *t == kind)
        .map(|(e, _)| *e);
    match (status, ext) {
        (200..=299, Some(ext)) => {
            let mut body = Vec::new();
            let reader = response.body_mut().as_reader();
            match reader.take(MAX_BYTES + 1).read_to_end(&mut body) {
                Ok(n) if n as u64 <= MAX_BYTES => Fetched::Image(body, ext),
                _ => Fetched::Failed,
            }
        }
        (200..=299, None) | (404, _) => Fetched::Missing,
        _ => Fetched::Failed,
    }
}

/// The cached image for `key`, else what `fetch` brings (kept), unless it was missed within the day.
fn through_cache(key: &str, fetch: impl FnOnce() -> Fetched) -> Option<Vec<u8>> {
    if let Some(bytes) = cached(key) {
        return Some(bytes);
    }
    if missed_recently(key) {
        return None;
    }
    let dir = cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    match fetch() {
        Fetched::Image(bytes, ext) => {
            let _ = std::fs::write(dir.join(format!("{key}.{ext}")), &bytes);
            Some(bytes)
        }
        Fetched::Missing => {
            let _ = std::fs::write(dir.join(format!("{key}.miss")), b"");
            None
        }
        Fetched::Failed => None,
    }
}

/// Only https URLs on public hosts are fetched.
fn fetchable(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host
        .rsplit_once(':')
        .map(|(h, _)| h)
        .unwrap_or(host)
        .to_lowercase();
    !host.contains('@')
        && host.contains('.')
        && !host.ends_with(".localhost")
        && !host.ends_with(".local")
        && !host.ends_with(".internal")
        && host.parse::<std::net::IpAddr>().is_err()
}

fn from_url(url: &str) -> Option<Vec<u8>> {
    if !fetchable(url) {
        return None;
    }
    through_cache(&key_of(url), || match agent().get(url).call() {
        Ok(r) => read_image(r),
        Err(_) => Fetched::Failed,
    })
}

/// The lookup name PX86's database keys titles by (region and revision tags dropped, letters and digits only).
fn lookup_name(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    let mut tag = String::new();
    for ch in title.chars() {
        match ch {
            '(' | '[' => {
                depth += 1;
                tag.clear();
            }
            ')' | ']' if depth > 0 => {
                depth -= 1;
                let t = tag.trim().to_lowercase();
                let region = t.split([',', '/', '+', '-']).all(|p| {
                    REGIONS.iter().any(|r| r.eq_ignore_ascii_case(p.trim()))
                        || ["eu", "ntsc", "pal", "u", "e", "j", "w"].contains(&p.trim())
                });
                let revision = t.starts_with("rev");
                if !region && !revision {
                    out.push_str(&tag);
                }
            }
            _ if depth > 0 => tag.push(ch),
            _ => out.push(ch),
        }
    }
    alnum(&out)
}

fn from_game_db(console: &str, serial: &str, title: &str) -> Option<Vec<u8>> {
    let key = key_of(&format!("{GAME_DB}#{console}/{serial}/{title}"));
    through_cache(&key, || {
        let agent = agent();
        let body = json!({
            "console": console, "region": "", "serial": serial, "title": title,
            "lookupName": lookup_name(title), "hashes": [],
        });
        let found = match agent
            .post(&format!("{GAME_DB}api/games/resolve"))
            .header("Content-Type", "application/json")
            .send(body.to_string())
        {
            Ok(r) => r,
            Err(_) => return Fetched::Failed,
        };
        match found.status().as_u16() {
            200..=299 => {}
            400 | 404 => return Fetched::Missing,
            _ => return Fetched::Failed,
        }
        let mut found = found;
        let Ok(text) = found.body_mut().read_to_string() else {
            return Fetched::Failed;
        };
        let Ok(game) = serde_json::from_str::<Value>(&text) else {
            return Fetched::Failed;
        };
        let id = game["artworkId"].as_u64().unwrap_or(0);
        let same_console = game["console"]
            .as_str()
            .is_some_and(|c| c.eq_ignore_ascii_case(console));
        if !same_console || game["hasArtwork"].as_bool() != Some(true) || id == 0 {
            return Fetched::Missing;
        }
        match agent.get(&format!("{GAME_DB}api/artworks/{id}")).call() {
            Ok(r) => read_image(r),
            Err(_) => Fetched::Failed,
        }
    })
}

fn fetch(sources: Vec<Source>, game: Game) -> Option<Vec<u8>> {
    sources.into_iter().find_map(|s| match s {
        Source::Folder(folder) => from_folder(&folder, &game),
        Source::GameDb {
            console,
            serial,
            title,
        } => from_game_db(&console, &serial, &title),
        Source::Url(url) => from_url(&url),
    })
}

// ── The cover, as the views ask for it ───────────────────────────────────────

/// A cover: its picture and its shape (width over height), or none for this game.
#[derive(Clone)]
pub enum Cover {
    Loading,
    Ready(Arc<RenderImage>, f32),
    None,
}

#[derive(Default)]
struct Covers(HashMap<(Game, Vec<Source>), Cover>);

impl Global for Covers {}

/// A PS2 case, width over height: the box's shape before a picture loads, and of the initials' case.
pub const CASE_ASPECT: f32 = 0.71;

/// The box's shape for a picture: its own, kept between a very tall case and a wide one.
pub fn cover_aspect(width: u32, height: u32) -> f32 {
    if width == 0 || height == 0 {
        return CASE_ASPECT;
    }
    (width as f32 / height as f32).clamp(0.5, 1.6)
}

fn decode(bytes: &[u8]) -> Option<(Arc<RenderImage>, f32)> {
    let mut rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    let aspect = cover_aspect(rgba.width(), rgba.height());
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some((
        Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(
            rgba
        )])),
        aspect,
    ))
}

/// The game's cover, looked for (off the UI thread) the first time it is asked for; the windows redraw when it is
/// found or known to be missing.
pub fn cover(cx: &mut App, game: &Game) -> Cover {
    let sources = sources(cx, game);
    if sources.is_empty() {
        return Cover::None;
    }
    let key = (game.clone(), sources.clone());
    if let Some(c) = cx.try_global::<Covers>().and_then(|c| c.0.get(&key)) {
        return c.clone();
    }
    cx.default_global::<Covers>()
        .0
        .insert(key.clone(), Cover::Loading);
    let wanted = game.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let found = cx
            .background_executor()
            .spawn(async move { fetch(sources, wanted).and_then(|b| decode(&b)) })
            .await;
        cx.update(|cx| {
            let cover = match found {
                Some((image, aspect)) => Cover::Ready(image, aspect),
                None => Cover::None,
            };
            cx.default_global::<Covers>().0.insert(key, cover);
            cx.refresh_windows();
        });
    })
    .detach();
    Cover::Loading
}

/// Up to two initials for the case drawn without a picture ("Grand Theft Auto" is "GT").
pub fn initials(title: &str) -> String {
    let text: String = title
        .split(|c: char| c.is_whitespace() || c == '-' || c == ':')
        .filter(|w| w.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()))
        .take(2)
        .filter_map(|w| w.chars().next())
        .collect::<String>()
        .to_uppercase();
    if text.is_empty() { "?".into() } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_serials() {
        assert_eq!(normalize_serial("slus_202.65"), "SLUS-20265");
        assert_eq!(normalize_serial("SCUS97275"), "SCUS-97275");
        assert_eq!(normalize_serial("SLES-50330"), "SLES-50330");
        assert_eq!(normalize_serial("amce"), "AMCE");
    }

    #[test]
    fn knows_ps2_games_by_serial() {
        let g = known_game("ps2", "scus_972.75").expect("in the list");
        assert!(!g.title.is_empty());
        assert!(known_game("nds", "SCUS-97275").is_none());
    }

    #[test]
    fn finds_a_release_with_a_cover() {
        let index = CoverIndex {
            game: 5,
            serials: vec!["AC00101A".into(), "AC00102E".into(), "AC00203J".into()],
        };
        assert_eq!(
            cover_serial_in(&index, "AC00101A").as_deref(),
            Some("AC00101A")
        );
        // Another version of the game, for the same region first.
        assert_eq!(
            cover_serial_in(&index, "AC00105E").as_deref(),
            Some("AC00102E")
        );
        assert_eq!(
            cover_serial_in(&index, "AC00105J").as_deref(),
            Some("AC00101A")
        );
        assert_eq!(cover_serial_in(&index, "AC00301A"), None);
    }

    #[test]
    fn links_xbox_covers_through_the_packs_index() {
        let index = cover_index("xbox").expect("the Xbox pack names covers.json");
        assert_eq!(index.game, 5);
        let url = public_cover("xbox", "AC00101A").expect("a cover");
        assert_eq!(
            url,
            "https://raw.githubusercontent.com/MobCat/MobCats-original-xbox-game-list/main/thumbnail/AC/AC00101A.jpg"
        );
        assert!(public_cover("xbox", "ZZ99999Z").is_none());
        assert!(public_cover("ps2", "SCUS-97275").is_some_and(|u| u.ends_with("/SCUS-97275.jpg")));
    }

    #[test]
    fn fills_cover_urls() {
        assert_eq!(
            cover_url("https://x.test/c/{serial}.jpg", "SCUS-97275"),
            "https://x.test/c/SCUS-97275.jpg"
        );
        assert_eq!(
            cover_url("https://x.test/{serial:4}/{serial}", "AMCE"),
            "https://x.test/AMCE/AMCE"
        );
        assert_eq!(
            cover_url("https://x.test/{serial:2}.png", "A B"),
            "https://x.test/A%20.png"
        );
    }

    #[test]
    fn keys_names_as_no_intro_writes_them() {
        assert_eq!(
            name_key("Mario Kart DS (USA) (En,Fr).jpg"),
            ("mariokartds".into(), "usa".into())
        );
        assert_eq!(
            name_key("Mario-Kart-DS--USA---En-Fr-.jpg"),
            ("mariokartds".into(), "usa".into())
        );
        assert_eq!(
            name_key("SCUS-97275.png"),
            ("scus97275".into(), String::new())
        );
    }

    #[test]
    fn matches_art_by_file_serial_and_title() {
        let art = index_art(&[
            "Mario Kart DS (Europe).jpg".into(),
            "Mario Kart DS (USA).jpg".into(),
            "SCUS-97275.png".into(),
            "notes.txt".into(),
        ]);
        let game = |serial: &str, title: &str, file: &str| Game {
            serial: serial.into(),
            title: title.into(),
            file: file.into(),
            ..Default::default()
        };
        assert_eq!(
            match_art(&art, &game("", "", "C:\\roms\\Mario Kart DS (Europe).nds")).as_deref(),
            Some("Mario Kart DS (Europe).jpg")
        );
        assert_eq!(
            match_art(&art, &game("SCUS-97275", "", "")).as_deref(),
            Some("SCUS-97275.png")
        );
        assert_eq!(
            match_art(&art, &game("AMCE", "Mario Kart DS", "")).as_deref(),
            Some("Mario Kart DS (USA).jpg")
        );
        assert_eq!(
            match_art(&art, &game("AMCP", "MARIOKART", "")).as_deref(),
            Some("Mario Kart DS (Europe).jpg")
        );
        assert_eq!(match_art(&art, &game("", "Unknown Game", "")), None);
    }

    #[test]
    fn drops_region_tags_from_lookup_names() {
        assert_eq!(lookup_name("Mario Kart DS (USA) (Rev 1)"), "mariokartds");
        assert_eq!(
            lookup_name("Ratchet & Clank (Greatest Hits)"),
            "ratchetclankgreatesthits"
        );
    }

    /// Over the network: `cargo test -- --ignored downloads_over_https`.
    #[test]
    #[ignore]
    fn downloads_over_https() {
        let url = "https://raw.githubusercontent.com/xlenore/ps2-covers/main/covers/default/SCUS-97275.jpg";
        match agent().get(url).call().map(read_image) {
            Ok(Fetched::Image(bytes, ext)) => {
                assert_eq!(ext, "jpg");
                assert!(decode(&bytes).is_some());
            }
            _ => panic!("no picture from {url}"),
        }
    }

    #[test]
    fn fetches_only_public_https() {
        assert!(fetchable("https://raw.githubusercontent.com/a/b.jpg"));
        assert!(!fetchable("http://example.com/a.jpg"));
        assert!(!fetchable("https://localhost/a.jpg"));
        assert!(!fetchable("https://127.0.0.1/a.jpg"));
    }

    #[test]
    fn shares_the_web_builds_cache_names() {
        // The server keys a download by the SHA-1 of its URL, in lower-case hex.
        assert_eq!(key_of("abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(initials("Grand Theft Auto: San Andreas"), "GT");
        assert_eq!(cover_aspect(0, 10), CASE_ASPECT);
    }
}
