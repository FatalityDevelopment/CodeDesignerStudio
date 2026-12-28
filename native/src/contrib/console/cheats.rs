//! Cheats (`web/src/contrib/console/cheatModel.ts`, `cheatLists.ts`, `cdsLanguage.ts`): a game's cheat lists, each
//! cheat a name, a section, on or off, and its source (raw codes and Code Designer Script, mixed: a raw
//! `AAAAAAAA VVVVVVVV` line is CDS too), with notes. Lists are JSON files, `cheats/<serial>/<list>.json` in the open
//! folder (in Studio's own folder with none open), the same files the web build writes. Scripts compile with the
//! emulator's own compiler (`<program> cds compile - --json`), so what is written here is what the emulator runs.
//! Codes go to the emulator once (memory writes) or to its cheat engine (Cheats.Add, applied every frame).
//! Codes in a device's own format (CodeBreaker v7, Action Replay MAX, GameShark…) are recognised and read through the
//! console's cheat formats (`platform::cheats`) first: on the PS2 into raw codes, elsewhere into the format the
//! engine runs.

use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use gpui_kit::{App, AsyncApp, Global};
use serde_json::Value;

use super::{
    cdp::{self, pb},
    cheat_groups::{self, Removed},
    launch, target,
};
use crate::{
    base::storage,
    platform::{
        cheats::{self as formats, CheatFormat, OptionValues},
        configuration,
    },
};

pub const FOLDER: &str = "cheats";

// ── The model ───────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Cheat {
    pub name: String,
    pub section: Option<String>,
    pub enabled: bool,
    /// Raw codes and CDS.
    pub source: String,
    pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct CheatList {
    pub title: String,
    /// The game's serial.
    pub game: Option<String>,
    pub cheats: Vec<Cheat>,
}

fn text(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn some(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// A list from its file's text; a cheat without a name or source is kept with defaults.
pub fn parse_list(json: &str, fallback_title: &str) -> Result<CheatList, String> {
    let data: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let cheats = data
        .get("cheats")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.is_object())
        .map(|c| Cheat {
            name: text(c, "name"),
            section: some(text(c, "section")),
            enabled: c.get("enabled").and_then(Value::as_bool) != Some(false),
            source: text(c, "source"),
            notes: some(text(c, "notes")),
        })
        .collect();
    Ok(CheatList {
        title: some(text(&data, "title")).unwrap_or_else(|| fallback_title.to_owned()),
        game: some(text(&data, "game")),
        cheats,
    })
}

/// A list as its file holds it (2-space JSON, empty fields left out).
pub fn serialize_list(list: &CheatList) -> String {
    let cheats: Vec<Value> = list
        .cheats
        .iter()
        .map(|c| {
            let mut o = serde_json::Map::new();
            o.insert("name".into(), c.name.clone().into());
            if let Some(s) = &c.section {
                o.insert("section".into(), s.clone().into());
            }
            o.insert("enabled".into(), c.enabled.into());
            o.insert("source".into(), c.source.clone().into());
            if let Some(n) = &c.notes {
                o.insert("notes".into(), n.clone().into());
            }
            Value::Object(o)
        })
        .collect();
    let mut o = serde_json::Map::new();
    o.insert("title".into(), list.title.clone().into());
    if let Some(g) = &list.game {
        o.insert("game".into(), g.clone().into());
    }
    o.insert("cheats".into(), cheats.into());
    format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(o)).unwrap_or_default()
    )
}

/// A raw `AAAAAAAA VVVVVVVV` line.
pub fn is_raw_line(line: &str) -> bool {
    let mut parts = line.split_whitespace();
    let hex8 = |p: Option<&str>| {
        p.is_some_and(|p| p.len() == 8 && p.chars().all(|c| c.is_ascii_hexdigit()))
    };
    hex8(parts.next()) && hex8(parts.next()) && parts.next().is_none()
}

/// Pasted text as cheats: each `#Name`, `[Name]` or plain name line starts a cheat, the code lines under it are its
/// source. Lines before any name become one cheat named "Pasted".
pub fn parse_pasted(pasted: &str) -> Vec<Cheat> {
    let mut cheats: Vec<Cheat> = Vec::new();
    for raw in pasted.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        let bracket = line
            .strip_prefix('[')
            .and_then(|l| l.strip_suffix(']'))
            .filter(|l| !l.is_empty());
        let hash = line
            .strip_prefix('#')
            .map(str::trim)
            .filter(|l| !l.is_empty());
        if bracket.is_some() || hash.is_some() || !is_raw_line(line) {
            cheats.push(Cheat {
                name: bracket.or(hash).unwrap_or(line).trim().to_owned(),
                enabled: true,
                ..Default::default()
            });
            continue;
        }
        if cheats.is_empty() {
            cheats.push(Cheat {
                name: "Pasted".into(),
                enabled: true,
                ..Default::default()
            });
        }
        let current = cheats.last_mut().unwrap();
        let code = line
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_uppercase();
        if !current.source.is_empty() {
            current.source.push('\n');
        }
        current.source.push_str(&code);
    }
    cheats.retain(|c| !c.source.is_empty());
    cheats
}

/// A raw code as numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Code {
    pub code: u32,
    pub value: u32,
}

pub fn code_text(c: &Code) -> String {
    format!("{:08X} {:08X}", c.code, c.value)
}

/// Codes as memory writes, for sending once: 0/1/2 codes are byte, half and word writes at the address `mask` keeps
/// (EE RAM's offset on the PS2, the CPU's address elsewhere). The others (increments, conditionals, timers, serial
/// writes) only make sense applied every frame, so they are counted, not written.
pub fn once_writes(codes: &[Code], mask: u32) -> (Vec<(u64, Vec<u8>)>, usize) {
    let mut writes: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut engine_only = 0;
    for c in codes {
        let size = match c.code >> 28 {
            0 => 1,
            1 => 2,
            2 => 4,
            _ => {
                engine_only += 1;
                continue;
            }
        };
        let address = u64::from(c.code & mask);
        let bytes = c.value.to_le_bytes()[..size].to_vec();
        match writes.last_mut() {
            Some((at, data)) if *at + data.len() as u64 == address => data.extend(bytes),
            _ => writes.push((address, bytes)),
        }
    }
    (writes, engine_only)
}

/// Codes as a .bin of raw pairs: code then value, each a little-endian word.
pub fn codes_binary(codes: &[Code]) -> Vec<u8> {
    codes
        .iter()
        .flat_map(|c| {
            c.code
                .to_le_bytes()
                .into_iter()
                .chain(c.value.to_le_bytes())
        })
        .collect()
}

/// The name a list's codes are applied under by the emulator's cheat engine.
pub fn engine_name(list: &CheatList) -> String {
    format!("list: {}", list.title)
}

/// `3 codes`, `1 code`.
pub fn plural(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

// ── What the compiler reports (`ps2 cds … --json`) ──────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub error: bool,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct CdsResult {
    pub errors: bool,
    pub diagnostics: Vec<Diagnostic>,
    /// Code, value and the source line it came from.
    pub codes: Vec<(Code, u32)>,
}

impl CdsResult {
    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            errors: true,
            diagnostics: vec![Diagnostic {
                error: true,
                line: 1,
                column: 1,
                message: message.into(),
            }],
            codes: Vec::new(),
        }
    }

    pub fn code_list(&self) -> Vec<Code> {
        self.codes.iter().map(|(c, _)| *c).collect()
    }

    pub fn codes_text(&self) -> String {
        self.codes
            .iter()
            .map(|(c, _)| code_text(c))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn first_error(&self) -> Option<&Diagnostic> {
        self.diagnostics.iter().find(|d| d.error)
    }
}

fn hex(v: &Value, k: &str) -> Option<u32> {
    u32::from_str_radix(v.get(k)?.as_str()?.trim_start_matches("0x"), 16).ok()
}

pub fn parse_result(v: &Value) -> CdsResult {
    let num = |d: &Value, k: &str| d.get(k).and_then(Value::as_u64).unwrap_or(1) as u32;
    CdsResult {
        errors: v.get("errors").and_then(Value::as_bool).unwrap_or(false),
        diagnostics: v
            .get("diagnostics")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|d| Diagnostic {
                error: text(d, "severity") != "warning",
                line: num(d, "line"),
                column: num(d, "column"),
                message: text(d, "message"),
            })
            .collect(),
        codes: v
            .get("codes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|c| {
                Some((
                    Code {
                        code: hex(c, "code")?,
                        value: hex(c, "value")?,
                    },
                    num(c, "line"),
                ))
            })
            .collect(),
    }
}

/// Plain codes (a console without a CDS compiler): each `AAAAAAAA VVVVVVVV` line as it is.
pub fn compile_plain(source: &str) -> CdsResult {
    let mut r = CdsResult::default();
    for (i, line) in source.lines().enumerate() {
        let l = line.trim();
        if l.is_empty() || l.starts_with("//") || l.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = l
            .split(|c: char| c.is_whitespace() || c == ':')
            .filter(|p| !p.is_empty())
            .collect();
        match parts.as_slice() {
            [a, b] if is_raw_line(&format!("{a} {b}")) => r.codes.push((
                Code {
                    code: u32::from_str_radix(a, 16).unwrap_or(0),
                    value: u32::from_str_radix(b, 16).unwrap_or(0),
                },
                i as u32 + 1,
            )),
            _ => {
                r.errors = true;
                r.diagnostics.push(Diagnostic {
                    error: true,
                    line: i as u32 + 1,
                    column: 1,
                    message: "Not a code (AAAAAAAA VVVVVVVV).".into(),
                });
            }
        }
    }
    r
}

/// A code line's words: `AAAAAAAA VVVVVVVV` (or with a colon between).
fn code_words(line: &str) -> Option<Code> {
    let parts: Vec<&str> = line
        .split(|c: char| c.is_whitespace() || c == ':')
        .filter(|p| !p.is_empty())
        .collect();
    match parts.as_slice() {
        [a, b] if is_raw_line(&format!("{a} {b}")) => Some(Code {
            code: u32::from_str_radix(a, 16).ok()?,
            value: u32::from_str_radix(b, 16).ok()?,
        }),
        _ => None,
    }
}

/// The codes of a converted list, each with its line in it.
fn codes_of(text: &str) -> Vec<(Code, u32)> {
    text.lines()
        .enumerate()
        .filter_map(|(i, l)| Some((code_words(l)?, i as u32 + 1)))
        .collect()
}

/// A conversion that failed, as a compile result: its "Line N: …" at that line, else at the first.
fn conversion_failed(from: &CheatFormat, message: &str) -> CdsResult {
    let at = message.strip_prefix("Line ").and_then(|rest| {
        let (n, text) = rest.split_once(": ")?;
        Some((n.parse::<u32>().ok()?, text))
    });
    let (line, text) = at.unwrap_or((1, message));
    CdsResult {
        errors: true,
        diagnostics: vec![Diagnostic {
            error: true,
            line,
            column: 1,
            message: format!("{}: {text}", from.name),
        }],
        codes: Vec::new(),
    }
}

/// Codes in one of the console's device formats (not its raw one): the format they are in, and them as raw codes
/// (titles and notes kept), or why they could not be read. None for raw codes, scripts and text without codes.
pub fn device_codes_as_raw(
    list: &[CheatFormat],
    source: &str,
) -> Option<(CheatFormat, Result<String, String>)> {
    let from = formats::detect(list, source).filter(|f| !f.raw)?;
    let raw = list.iter().find(|f| f.raw)?;
    Some((
        from,
        formats::convert(source, &from, raw, &OptionValues::new()),
    ))
}

/// Device codes read as raw codes, as a compile result: the codes, and the notes the conversion added on codes it
/// could not translate (`// …` lines the source did not have) as errors.
fn device_result(source: &str, raw: &str) -> CdsResult {
    let diagnostics: Vec<Diagnostic> = raw
        .lines()
        .enumerate()
        .filter(|(_, l)| l.starts_with("// ") && !source.lines().any(|s| s == *l))
        .map(|(i, l)| Diagnostic {
            error: true,
            line: i as u32 + 1,
            column: 1,
            message: l[3..].to_owned(),
        })
        .collect();
    CdsResult {
        errors: !diagnostics.is_empty(),
        diagnostics,
        codes: codes_of(raw),
    }
}

/// Plain codes (a console without a CDS script here) in whichever of the console's formats they are, written in
/// the engine's (`engine`, as the engine names it: "nds-ar"). Codes already in it are read as they are.
pub fn compile_plain_in(list: &[CheatFormat], engine: &str, source: &str) -> CdsResult {
    let engine = engine.replacen('-', ".", 1);
    let Some(target) = list
        .iter()
        .find(|f| f.id == engine)
        .or_else(|| list.iter().find(|f| f.raw))
    else {
        return compile_plain(source);
    };
    let from = formats::detect(list, source).unwrap_or(*target);
    if from == *target {
        return compile_plain(source);
    }
    match formats::convert(source, &from, target, &OptionValues::new()) {
        Ok(text) => CdsResult {
            codes: codes_of(&text),
            ..Default::default()
        },
        Err(e) => conversion_failed(&from, &e),
    }
}

/// The cheat formats Studio has for a console: none while its pack is turned off.
pub fn console_formats(cx: &App, console: &str) -> Vec<CheatFormat> {
    if !crate::contrib::packs::is_enabled(cx, console) {
        return Vec::new();
    }
    formats::formats(cx, Some(console))
}

/// Codes in the engine's format as raw codes (0/1/2 writing 8/16/32 bits), for writing once; None when they cannot
/// be read so.
fn engine_codes_as_raw(cx: &App, codes: &[Code]) -> Option<Vec<Code>> {
    let console = console_id(cx);
    if console == "ps2" {
        return Some(codes.to_vec());
    }
    let list = console_formats(cx, &console);
    let engine = engine_format(cx).replacen('-', ".", 1);
    let (Some(studio), Some(raw)) = (
        list.iter().find(|f| f.id == engine),
        list.iter().find(|f| f.raw),
    ) else {
        return Some(codes.to_vec());
    };
    if studio.raw {
        return Some(codes.to_vec());
    }
    let text = codes.iter().map(code_text).collect::<Vec<_>>().join("\n");
    let raw = formats::convert(&text, studio, raw, &OptionValues::new()).ok()?;
    Some(codes_of(&raw).into_iter().map(|(c, _)| c).collect())
}

/// The connected console ("ps2", "nds", "xbox"), or the PS2 with none connected.
pub fn console_id(cx: &App) -> String {
    target::description(cx)
        .and_then(|d| d.system.as_ref())
        .map(|s| s.id.clone())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| "ps2".into())
}

/// Whether a source goes through a CDS compiler: every PS2 source (raw codes are CDS too); on another console with a
/// dialect, a source that reads as a script; elsewhere plain codes.
pub fn is_script(cx: &App, source: &str) -> bool {
    let console = console_id(cx);
    console == "ps2" || (super::consoles::dialect(&console).is_some() && looks_like_script(source))
}

/// A source with a line that is not a code and starts like a statement (a word, a `:label` or a brace).
pub fn looks_like_script(source: &str) -> bool {
    source.lines().any(|raw| {
        let line = raw
            .split("//")
            .next()
            .unwrap_or("")
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        !line.is_empty()
            && !is_raw_line(&line.replace(':', " "))
            && line.starts_with(|c: char| c.is_ascii_alphabetic() || "_:{}".contains(c))
    })
}

/// The emulator that compiles a console's scripts: its pack's first launch configuration's program (any
/// configuration's when its pack has none).
pub fn compiler_program(cx: &App, console: &str) -> Option<String> {
    let mut program = crate::contrib::packs::launch_configurations_for(cx, console)
        .into_iter()
        .find_map(|c| c.get("program").and_then(Value::as_str).map(str::to_owned))
        .or_else(|| {
            (console == "ps2")
                .then(|| {
                    launch::configurations(cx)
                        .into_iter()
                        .next()
                        .map(|c| c.program)
                })
                .flatten()
        })?;
    while let Some(start) = program.find("${config:") {
        let len = program[start..].find('}')?;
        let key = program[start + 9..start + len].to_owned();
        let value = match configuration::get(cx, &key) {
            Value::String(s) => s,
            _ => String::new(),
        };
        program.replace_range(start..start + len + 1, &value);
    }
    (!program.trim().is_empty()).then_some(program)
}

/// Runs the compiler (off the UI thread): `<program> cds compile - --json`, the script on standard input, includes
/// found from `dir`.
pub fn run_cds(program: &str, source: &str, dir: Option<&Path>) -> Result<CdsResult, String> {
    run_cds_json(program, source, dir).map(|v| parse_result(&v))
}

/// The compiler's JSON as it gave it (with its sidecars: asserts, breakpoints, watchpoints, logs).
pub fn run_cds_json(program: &str, source: &str, dir: Option<&Path>) -> Result<Value, String> {
    let mut command = Command::new(program);
    command
        .args(["cds", "compile", "-", "--json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = dir.filter(|d| d.is_dir()) {
        command.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("The CDS compiler ({program}) could not start: {e}"))?;
    // Written beside the reading: with both on one thread, a long script and a compiler that already answers would
    // wait for each other.
    let stdin = child.stdin.take();
    let out = std::thread::scope(|threads| {
        threads.spawn(move || {
            if let Some(mut stdin) = stdin {
                let _ = stdin.write_all(source.as_bytes());
            }
        });
        child.wait_with_output()
    })
    .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    let text = stdout.trim();
    if text.starts_with('{')
        && let Ok(v) = serde_json::from_str::<Value>(text)
    {
        return Ok(v);
    }
    let detail = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    let detail = if detail.is_empty() {
        "no output".into()
    } else {
        detail
    };
    Err(
        if detail.to_lowercase().contains("unknown command")
            || detail.to_lowercase().contains("usage")
        {
            format!("This emulator has no CDS compiler (`cds` command): {detail}")
        } else {
            format!("The CDS compiler failed: {detail}")
        },
    )
}

// ── The game's lists ────────────────────────────────────────────────────────

/// A list and the file it is kept in (its name without `.json`).
#[derive(Clone, Debug, PartialEq)]
pub struct ListFile {
    pub file: String,
    pub list: CheatList,
}

#[derive(Default)]
pub struct Lists {
    pub game: String,
    pub lists: Vec<ListFile>,
    /// The list the manager shows, by file.
    pub active: String,
    /// Compiles by source (and console), so unchanged cheats are not compiled again.
    compiled: HashMap<String, CdsResult>,
    /// The codes the engine took, by emulator (its address) and name: the PS2's engine lists what it holds without
    /// the codes.
    sent: HashMap<(String, String), Vec<Code>>,
    loaded_for: Option<(String, Option<PathBuf>)>,
}

impl Global for Lists {}

/// The running game's serial, or "unknown".
pub fn game_key(cx: &App) -> String {
    target::description(cx)
        .and_then(|d| d.game.as_ref())
        .map(|g| g.serial.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

/// Where lists are kept: `cheats/` in the open folder, else in Studio's own folder.
pub fn cheats_dir(cx: &App) -> PathBuf {
    crate::contrib::files::folder(cx)
        .map(|f| f.join(FOLDER))
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
                .join("CodeDesignerStudio")
                .join(FOLDER)
        })
}

/// Where scripts find their includes: the open folder.
pub fn script_folder(cx: &App) -> Option<PathBuf> {
    crate::contrib::files::folder(cx)
}

pub fn file_name_for(title: &str) -> String {
    let name: String = title
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = name.trim().to_owned();
    if name.is_empty() {
        "cheats".into()
    } else {
        name
    }
}

fn read_lists(dir: &Path) -> (Vec<ListFile>, Vec<String>) {
    let mut lists = Vec::new();
    let mut errors = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        if !path.is_file()
            || !path
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"))
        {
            continue;
        }
        let file = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        match std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|t| parse_list(&t, &file))
        {
            Ok(list) => lists.push(ListFile { file, list }),
            Err(err) => errors.push(format!(
                "Cheat list {} could not be read: {err}",
                path.display()
            )),
        }
    }
    lists.sort_by(|a, b| {
        a.list
            .title
            .to_lowercase()
            .cmp(&b.list.title.to_lowercase())
    });
    (lists, errors)
}

/// Loads the running game's lists when the game or the folder changed (views call this as they draw).
pub fn ensure_loaded(cx: &mut App) {
    let game = game_key(cx);
    let folder = crate::contrib::files::folder(cx);
    let key = (game.clone(), folder);
    if cx.default_global::<Lists>().loaded_for.as_ref() == Some(&key) {
        return;
    }
    reload(cx);
}

/// Reads the running game's lists again from disk.
pub fn reload(cx: &mut App) {
    let game = game_key(cx);
    let folder = crate::contrib::files::folder(cx);
    let (lists, errors) = read_lists(&cheats_dir(cx).join(&game));
    for e in errors {
        target::log(cx, format!("[error] {e}"));
    }
    let remembered = storage::get_string(&format!("cheatLists.active.{game}")).unwrap_or_default();
    let state = cx.default_global::<Lists>();
    state.active = if lists.iter().any(|l| l.file == remembered) {
        remembered
    } else {
        lists.first().map(|l| l.file.clone()).unwrap_or_default()
    };
    state.game = game.clone();
    state.lists = lists;
    state.loaded_for = Some((game, folder));
    cx.refresh_windows();
}

pub fn lists(cx: &App) -> &[ListFile] {
    cx.try_global::<Lists>()
        .map(|l| l.lists.as_slice())
        .unwrap_or_default()
}

pub fn active(cx: &App) -> Option<&ListFile> {
    let state = cx.try_global::<Lists>()?;
    state
        .lists
        .iter()
        .find(|l| l.file == state.active)
        .or(state.lists.first())
}

pub fn set_active(cx: &mut App, file: &str) {
    let state = cx.default_global::<Lists>();
    state.active = file.to_owned();
    storage::set(&format!("cheatLists.active.{}", state.game), file);
    cx.refresh_windows();
}

/// Writes a list's file.
fn write_list(cx: &App, game: &str, entry: &ListFile) -> Result<(), String> {
    let dir = cheats_dir(cx).join(game);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let mut list = entry.list.clone();
    list.game.get_or_insert_with(|| game.to_owned());
    crate::base::safe_file::write_quick(
        &dir.join(format!("{}.json", entry.file)),
        serialize_list(&list).as_bytes(),
    )
    .map_err(|e| e.to_string())
}

/// Replaces a list (by file) and saves it.
pub fn put_list(cx: &mut App, file: &str, list: CheatList) {
    let state = cx.default_global::<Lists>();
    let entry = ListFile {
        file: file.to_owned(),
        list,
    };
    match state.lists.iter_mut().find(|l| l.file == file) {
        Some(l) => *l = entry.clone(),
        None => state.lists.push(entry.clone()),
    }
    let game = state.game.clone();
    if let Err(e) = write_list(cx, &game, &entry) {
        target::log(
            cx,
            format!("[error] The cheat list could not be saved: {e}"),
        );
    }
    cx.refresh_windows();
}

/// The game whose lists are loaded.
pub fn loaded_game(cx: &App) -> String {
    cx.try_global::<Lists>()
        .map(|l| l.game.clone())
        .unwrap_or_default()
}

/// Puts a deleted cheat back (`cheat_groups::put_back` says where); its place, or None when its game's lists are not
/// the ones loaded now.
pub fn restore_cheat(cx: &mut App, game: &str, file: &str, removed: Removed) -> Option<usize> {
    if loaded_game(cx) != game {
        return None;
    }
    let mut list = lists(cx).iter().find(|l| l.file == file)?.list.clone();
    let at = cheat_groups::put_back(&mut list.cheats, removed);
    put_list(cx, file, list);
    Some(at)
}

pub fn create_list(cx: &mut App, title: &str) -> String {
    let state = cx.default_global::<Lists>();
    let taken: Vec<String> = state.lists.iter().map(|l| l.file.to_lowercase()).collect();
    let base = file_name_for(title);
    let mut file = base.clone();
    let mut n = 2;
    while taken.contains(&file.to_lowercase()) {
        file = format!("{base} {n}");
        n += 1;
    }
    let game = state.game.clone();
    put_list(
        cx,
        &file,
        CheatList {
            title: title.to_owned(),
            game: Some(game),
            cheats: Vec::new(),
        },
    );
    set_active(cx, &file);
    file
}

pub fn delete_list(cx: &mut App, file: &str) {
    let state = cx.default_global::<Lists>();
    state.lists.retain(|l| l.file != file);
    let game = state.game.clone();
    let path = cheats_dir(cx).join(game).join(format!("{file}.json"));
    let _ = std::fs::remove_file(path);
    cx.refresh_windows();
}

/// Adds cheats to a list (the active one, or a new "Cheats" list when there is none).
pub fn add_cheats(cx: &mut App, cheats: Vec<Cheat>) {
    ensure_loaded(cx);
    let file = match active(cx) {
        Some(l) => l.file.clone(),
        None => create_list(cx, "Cheats"),
    };
    let Some(mut list) = lists(cx)
        .iter()
        .find(|l| l.file == file)
        .map(|l| l.list.clone())
    else {
        return;
    };
    list.cheats.extend(cheats);
    put_list(cx, &file, list);
}

// ── Compiling and sending ───────────────────────────────────────────────────

fn compile_key(cx: &App, source: &str) -> String {
    format!(
        "{}\n{}\n{source}",
        target::description(cx)
            .and_then(|d| d.system.as_ref())
            .map(|s| s.id.clone())
            .unwrap_or_default(),
        script_folder(cx)
            .map(|p| p.display().to_string())
            .unwrap_or_default()
    )
}

/// Whether a script includes others: what it compiles to changes with them, so a compile done before is not reused.
fn has_includes(source: &str) -> bool {
    source.lines().any(|l| {
        let l = l.trim_start();
        l.get(..7)
            .is_some_and(|w| w.eq_ignore_ascii_case("include"))
            && l[7..].trim_start().starts_with('"')
    })
}

/// A compile already done for this source, if any.
pub fn compiled(cx: &App, source: &str) -> Option<CdsResult> {
    cx.try_global::<Lists>()?
        .compiled
        .get(&compile_key(cx, source))
        .cloned()
}

fn remember(cx: &mut App, key: String, result: CdsResult) {
    let cache = &mut cx.default_global::<Lists>().compiled;
    if cache.len() > 500 {
        cache.clear();
    }
    cache.insert(key, result);
}

/// Compiles a cheat's source (off the UI thread for scripts); `done` gets the result on the UI thread, always after
/// the caller's update ends: a result known at once (one compiled before, plain codes) would otherwise reach a
/// caller still updating the view its `done` updates again.
pub fn compile(cx: &mut App, source: String, done: impl FnOnce(CdsResult, &mut App) + 'static) {
    let done = move |result: CdsResult, cx: &mut App| cx.defer(move |cx| done(result, cx));
    if source.trim().is_empty() {
        done(CdsResult::default(), cx);
        return;
    }
    let key = compile_key(cx, &source);
    if !has_includes(&source)
        && let Some(r) = cx.default_global::<Lists>().compiled.get(&key).cloned()
    {
        done(r, cx);
        return;
    }
    let mut source = source;
    // PS2 codes in a device's format (CodeBreaker v7, Action Replay MAX, GameShark…) are its raw codes first: as
    // they are when nothing else is there, else in the script they are part of.
    if console_id(cx) == "ps2"
        && let Some((from, raw)) = device_codes_as_raw(&console_formats(cx, "ps2"), &source)
    {
        let result = match raw {
            Err(e) => Some(conversion_failed(&from, &e)),
            Ok(raw) if !looks_like_script(&raw) => Some(device_result(&source, &raw)),
            Ok(raw) => {
                source = raw;
                None
            }
        };
        if let Some(result) = result {
            remember(cx, key, result.clone());
            done(result, cx);
            return;
        }
    }
    if !is_script(cx, &source) {
        let console = console_id(cx);
        let result = compile_plain_in(&console_formats(cx, &console), &engine_format(cx), &source);
        remember(cx, key, result.clone());
        done(result, cx);
        return;
    }
    let console = super::consoles::script_console(&source, Some(&console_id(cx))).to_owned();
    let Some(program) = compiler_program(cx, &console) else {
        done(
            CdsResult::failed(format!(
                "No {console} emulator to compile with: set its path in Consoles, or add a launch configuration."
            )),
            cx,
        );
        return;
    };
    let dir = script_folder(cx);
    let task = cx
        .background_executor()
        .spawn(async move { run_cds(&program, &source, dir.as_deref()) });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await.unwrap_or_else(CdsResult::failed);
        cx.update(|cx| {
            remember(cx, key, result.clone());
            done(result, cx);
        });
    })
    .detach();
}

/// What compiling a list gives: its codes, or the first cheat that did not compile and why.
///
/// Each cheat's codes are a block of their own: a failed compare skips the rest of its cheat, never the next one.
pub type ListCodes = Result<Vec<Vec<Code>>, (Cheat, CdsResult)>;
type ListDone = Box<dyn FnOnce(ListCodes, &mut App)>;

/// Compiles a list's ticked cheats; `done` gets their codes, or the first cheat that did not compile.
pub fn list_codes(cx: &mut App, list: CheatList, done: impl FnOnce(ListCodes, &mut App) + 'static) {
    let cheats: Vec<Cheat> = list
        .cheats
        .into_iter()
        .filter(|c| c.enabled && !c.source.trim().is_empty())
        .collect();
    fn step(
        cx: &mut App,
        mut rest: std::vec::IntoIter<Cheat>,
        mut codes: Vec<Vec<Code>>,
        done: ListDone,
    ) {
        let Some(cheat) = rest.next() else {
            done(Ok(codes), cx);
            return;
        };
        compile(cx, cheat.source.clone(), move |r, cx| {
            if r.errors {
                done(Err((cheat, r)), cx);
                return;
            }
            codes.push(r.code_list());
            step(cx, rest, codes, done);
        });
    }
    step(cx, cheats.into_iter(), Vec::new(), Box::new(done));
}

/// The format codes go to the engine in: the PS2's raw codes, else the engine's first format.
pub fn engine_format(cx: &App) -> String {
    let formats = target::description(cx)
        .map(|d| d.cheat_formats.clone())
        .unwrap_or_default();
    // A console with a dialect takes its scripts' format when the engine runs it (the DS's Action Replay codes).
    match super::consoles::dialect(&console_id(cx)) {
        Some(d) if formats.is_empty() || formats.iter().any(|f| f == d.format) => d.format.into(),
        _ => formats.first().cloned().unwrap_or_else(|| "raw".into()),
    }
}

/// Sends cheats' codes to the emulator's cheat engine under `name` (replacing what it held under it), or removes them
/// when there are none. A blank line between the cheats keeps them apart there. `done` says what happened.
pub fn send_to_engine(
    cx: &mut App,
    name: String,
    cheats: Vec<Vec<Code>>,
    done: impl FnOnce(Result<String, String>, &mut App) + 'static,
) {
    let Some(cdp) = target::connection(cx) else {
        done(Err("No emulator is connected.".into()), cx);
        return;
    };
    let code = engine_text(&cheats);
    let codes = cheats.concat();
    let format = engine_format(cx);
    let count = codes.len();
    let sent = (emulator(cx), name.clone());
    // Until the engine answers, nothing is known of what it holds.
    cx.default_global::<Lists>().sent.remove(&sent);
    let task = cdp::run(async move {
        let mut client = cdp.cheats_client();
        let _ = client
            .remove(pb::RemoveCheatRequest { id: name.clone() })
            .await;
        if count == 0 {
            return Ok(true);
        }
        client
            .add(pb::AddCheatRequest {
                cheat: Some(pb::Cheat {
                    id: String::new(),
                    name,
                    format,
                    code,
                    enabled: true,
                }),
            })
            .await
            .map(|r| r.into_inner().errors.is_empty())
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await;
        cx.update(|cx| {
            // Only what it took whole.
            if count > 0 && matches!(result, Ok(Ok(true))) {
                cx.default_global::<Lists>().sent.insert(sent, codes);
            }
            done(
                match result {
                    Ok(Ok(_)) if count == 0 => {
                        Ok("No cheat is ticked: the engine applies none of these.".into())
                    }
                    Ok(Ok(_)) => Ok(format!(
                        "The cheat engine applies {} every frame.",
                        plural(count, "code")
                    )),
                    Ok(Err(s)) => Err(cdp::describe(&s)),
                    Err(e) => Err(e),
                },
                cx,
            )
        });
    })
    .detach();
}

/// Cheats' codes as the engine reads them: a line each, a blank line between cheats.
fn engine_text(cheats: &[Vec<Code>]) -> String {
    cheats
        .iter()
        .filter(|codes| !codes.is_empty())
        .map(|codes| codes.iter().map(code_text).collect::<Vec<_>>().join("\n"))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Stops the engine applying what it holds under `name`.
pub fn remove_from_engine(cx: &mut App, name: String) {
    send_to_engine(cx, name, Vec::new(), |_, _| {});
}

/// Writes codes once (0/1/2 codes as memory writes); says how many bytes, and how many only the engine can apply.
pub fn send_once(
    cx: &mut App,
    codes: Vec<Code>,
    done: impl FnOnce(Result<String, String>, &mut App) + 'static,
) {
    let Some(cdp) = target::connection(cx) else {
        done(Err("No emulator is connected.".into()), cx);
        return;
    };
    // Written on the console's main CPU's bus; PS2 codes hold EE RAM's offset.
    let console = console_id(cx);
    let dialect = super::consoles::dialect(&console);
    let Some(space) = target::description(cx)
        .and_then(|d| dialect.and_then(|l| l.cpu(d)).or(d.cpus.first()))
        .map(|c| c.code_space.clone())
    else {
        done(
            Err("The emulator describes no CPU to write through.".into()),
            cx,
        );
        return;
    };
    let mask = if console == "ps2" {
        0x01ff_ffff
    } else {
        0x0fff_ffff
    };
    // Codes in another format than raw (the DS's Action Replay codes) are written as the raw codes they say.
    let (writes, engine_only) = match engine_codes_as_raw(cx, &codes) {
        Some(raw) => once_writes(&raw, mask),
        None => (Vec::new(), codes.len()),
    };
    let task = cdp::run(async move {
        let mut client = cdp.memory_client();
        let mut bytes = 0;
        for (address, data) in writes {
            bytes += data.len();
            client
                .write(pb::WriteMemoryRequest {
                    address: Some(pb::Address {
                        space: space.clone(),
                        address,
                    }),
                    data,
                })
                .await?;
        }
        Ok(tonic::Response::new(bytes))
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await;
        cx.update(|cx| {
            done(
                match result {
                    Ok(Ok(r)) => Ok(format!(
                        "Wrote {} bytes{}.",
                        r.into_inner(),
                        if engine_only > 0 {
                            format!("; {engine_only} codes (conditionals, timers…) only work in the cheat engine")
                        } else {
                            String::new()
                        }
                    )),
                    Ok(Err(s)) => Err(cdp::describe(&s)),
                    Err(e) => Err(e),
                },
                cx,
            )
        });
    })
    .detach();
}

/// The codes the engine applies under `name` now; `done` gets None when it applies none (or cannot say).
///
/// An emulator that lists its cheats without their codes (the PS2's) is taken to hold what Studio sent it under that
/// name; no codes at all when something else sent them, as which they are is not known then.
pub fn engine_codes(
    cx: &mut App,
    name: String,
    done: impl FnOnce(Option<Vec<Code>>, &mut App) + 'static,
) {
    let Some(cdp) = target::connection(cx) else {
        // After the caller's update, as the answer of an emulator comes.
        cx.defer(move |cx| done(None, cx));
        return;
    };
    let task = cdp::run(async move { cdp.cheats_client().list(pb::ListCheatsRequest {}).await });
    let sent = (emulator(cx), name.clone());
    cx.spawn(async move |cx: &mut AsyncApp| {
        let codes: Option<Vec<Code>> = match task.await {
            Ok(Ok(r)) => r
                .into_inner()
                .cheats
                .into_iter()
                .find(|c| c.id == name && c.enabled)
                .map(|c| codes_of(&c.code).into_iter().map(|(c, _)| c).collect()),
            _ => None,
        };
        cx.update(|cx| {
            let codes = codes.map(|codes| known_codes(codes, cx.default_global(), &sent));
            done(codes, cx)
        });
    })
    .detach();
}

/// The connected emulator, for what is remembered of it.
fn emulator(cx: &App) -> String {
    target::console(cx)
        .and_then(|c| c.address.clone())
        .unwrap_or_default()
}

/// The codes an engine lists, else those it took from Studio.
fn known_codes(listed: Vec<Code>, lists: &Lists, sent: &(String, String)) -> Vec<Code> {
    if listed.is_empty() {
        lists.sent.get(sent).cloned().unwrap_or_default()
    } else {
        listed
    }
}

/// Whether the engine applies a cheat's codes: they are among those it holds, one after the other.
pub fn holds(engine: &[Code], cheat: &[Code]) -> bool {
    !cheat.is_empty() && engine.windows(cheat.len()).any(|w| w == cheat)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_engine_that_lists_no_codes_holds_what_was_sent() {
        let code = |code| Code { code, value: 1 };
        let key = |a: &str| (a.to_owned(), "list: Any".to_owned());
        let mut lists = Lists::default();
        lists.sent.insert(key("one"), vec![code(1)]);
        assert_eq!(known_codes(vec![], &lists, &key("one")), [code(1)]);
        // What it lists itself is the truth.
        assert_eq!(known_codes(vec![code(2)], &lists, &key("one")), [code(2)]);
        // Another emulator, or sent by another program.
        assert!(known_codes(vec![], &lists, &key("two")).is_empty());
    }

    #[gpui_kit::test]
    fn says_what_no_engine_holds_after_the_callers_update(cx: &mut gpui_kit::TestAppContext) {
        let answered = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = answered.clone();
        cx.update(|cx| {
            engine_codes(cx, "list: Any".into(), move |codes, _| {
                assert!(codes.is_none());
                seen.set(true)
            });
            assert!(!answered.get());
        });
        assert!(answered.get());
    }

    #[gpui_kit::test]
    fn answers_a_compile_after_the_callers_update(cx: &mut gpui_kit::TestAppContext) {
        let answered = std::rc::Rc::new(std::cell::Cell::new(false));
        let seen = answered.clone();
        cx.update(|cx| {
            // A result compiled before is known at once, yet still comes after this update.
            let key = compile_key(cx, "20123456 00000001");
            remember(cx, key, CdsResult::default());
            compile(cx, "20123456 00000001".into(), move |_, _| seen.set(true));
            assert!(!answered.get());
        });
        cx.run_until_parked();
        assert!(answered.get());
    }

    #[test]
    fn reads_and_writes_lists_as_the_web_build() {
        let list = parse_list(
            r#"{"title":"SOCOM","cheats":[{"name":"Ammo","enabled":false,"source":"20123456 000003E8","section":"Weapons"},{"source":"x"}]}"#,
            "file",
        )
        .unwrap();
        assert_eq!(list.title, "SOCOM");
        assert!(!list.cheats[0].enabled);
        assert!(list.cheats[1].enabled);
        assert_eq!(list.cheats[0].section.as_deref(), Some("Weapons"));
        let again = parse_list(&serialize_list(&list), "file").unwrap();
        assert_eq!(again, list);
        assert!(!serialize_list(&list).contains("notes"));
    }

    #[test]
    fn splits_pasted_codes_into_cheats() {
        let c = parse_pasted(
            "20000000 00000001\n#Health\n20123456 000003e8\n[Ammo]\n20789abc   000001f4\n201000aa 00000001\n",
        );
        assert_eq!(c.len(), 3);
        assert_eq!(c[0].name, "Pasted");
        assert_eq!(c[1].source, "20123456 000003E8");
        assert_eq!(c[2].name, "Ammo");
        assert_eq!(c[2].source, "20789ABC 000001F4\n201000AA 00000001");
    }

    #[test]
    fn writes_simple_codes_once_and_counts_the_rest() {
        let codes = [
            Code {
                code: 0x2010_0000,
                value: 0x1122_3344,
            },
            Code {
                code: 0x1010_0004,
                value: 0x5566,
            },
            Code {
                code: 0xD010_0000,
                value: 1,
            },
        ];
        let (writes, engine_only) = once_writes(&codes, 0x01ff_ffff);
        assert_eq!(engine_only, 1);
        assert_eq!(
            writes,
            vec![(0x0010_0000, vec![0x44, 0x33, 0x22, 0x11, 0x66, 0x55])]
        );
        assert_eq!(
            codes_binary(&codes[..1]),
            [0, 0, 0x10, 0x20, 0x44, 0x33, 0x22, 0x11]
        );
    }

    #[test]
    fn keeps_cheats_apart_for_the_engine() {
        let codes =
            |text: &str| -> Vec<Code> { codes_of(text).into_iter().map(|(c, _)| c).collect() };
        let a = codes("D0100000 00000001\n20100004 00000002");
        let b = codes("20100008 00000003");
        assert_eq!(
            engine_text(&[a, Vec::new(), b]),
            "D0100000 00000001\n20100004 00000002\n\n20100008 00000003"
        );
        assert_eq!(engine_text(&[]), "");
    }

    #[test]
    fn knows_which_cheats_the_engine_holds() {
        let codes =
            |text: &str| -> Vec<Code> { codes_of(text).into_iter().map(|(c, _)| c).collect() };
        let engine = codes("20100000 00000001\n20100004 00000002\n20100008 00000003");
        assert!(holds(
            &engine,
            &codes("20100004 00000002\n20100008 00000003")
        ));
        // Changed since, in another order, or a cheat without codes.
        assert!(!holds(&engine, &codes("20100004 00000009")));
        assert!(!holds(
            &engine,
            &codes("20100008 00000003\n20100004 00000002")
        ));
        assert!(!holds(&engine, &[]));
        assert!(!holds(&[], &codes("20100000 00000001")));
    }

    #[test]
    fn reads_the_compiler_json() {
        let r = parse_result(&serde_json::json!({
            "errors": true,
            "diagnostics": [{"severity":"error","code":null,"line":2,"column":5,"message":"unknown"}],
            "codes": [{"code":"20123456","value":"000003E8","line":1}],
        }));
        assert!(r.errors);
        assert_eq!(r.first_error().unwrap().line, 2);
        assert_eq!(r.codes_text(), "20123456 000003E8");
        let p = compile_plain("20123456 000003e8\n\nnot a code");
        assert_eq!(p.codes.len(), 1);
        assert!(p.errors);
        assert_eq!(p.diagnostics[0].line, 3);
    }

    #[test]
    fn scripts_with_includes_are_told_apart() {
        assert!(has_includes("address $1000\n  Include \"lib/io.cds\"\nnop"));
        assert!(!has_includes(
            "// see include \"x\"\nincluded = 1\ninclude\né"
        ));
    }
}
