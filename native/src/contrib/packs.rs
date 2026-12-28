//! Console packs (`web/src/contrib/packs/`, `server/src/packs/`): one folder per console holding console.json (what
//! the console is, its emulators, settings and launch configurations) and the files it names (its game list,
//! controller pictures). Packs are read from disk at run time: a `packs` folder beside the program, the
//! checkout Studio was built from, or else those built into the program (`shipped_packs.rs`), and the user's own in
//! `%APPDATA%\CodeDesignerStudio\packs\<id>` (Install from Folder copies one there), which take the place of the
//! repository's with the same id. The Consoles view lists them as VS Code's Extensions view lists extensions:
//! where each console stands (ready, or what it needs), a page per pack with what it declares, Enable / Disable,
//! Uninstall, and each emulator's path and releases (`releases.rs`: Install, Update). A pack's script (main.js) runs in Code Designer Studio Legacy; here its
//! console.json counts.
//!
//! An extension pack has an extension.json instead: it turns on a feature Studio has that is not a console's (the
//! Map Editor), with its settings and the files it opens. The feature registers itself with [`register_feature`] and
//! is on while an enabled pack names it. The list, the page and installing are the same for both.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use gpui_kit::{
    AnyElement, App, AppContext, Context, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    component::menu::{ContextMenuExt, PopupMenuItem},
    div,
    prelude::FluentBuilder,
    px, relative, rgb,
};
use serde_json::{Value, json};

use super::releases::{self, Newest, Source};
use crate::{
    base::icons::{self, icon},
    platform::{
        commands::{self, Command},
        configuration::{self, Browse, Kind, Section, Setting},
        contributions::{self, EditorInput, EditorInstance, Location, View, ViewContainer},
    },
    theme,
};

pub const DISABLED: &str = "console.disabledPacks";
pub const EMULATOR_PATHS: &str = "console.emulatorPaths";
/// Whether the Consoles view asks GitHub for newer releases by itself.
const CHECK_RELEASES: &str = "console.checkReleases";
const DETAILS: &str = "packs.details";
/// What a console pack and an extension pack have at their top.
const MANIFESTS: [&str; 2] = ["console.json", "extension.json"];

#[derive(Clone, Debug)]
pub struct Emulator {
    pub id: String,
    pub name: String,
    pub description: String,
    pub programs: Vec<String>,
    /// The setting holding its path; without one the path lives in console.emulatorPaths.
    pub path_setting: Option<String>,
    /// How a console workspace starts it (`${game}`, `${bios}`, `${firmware:<name>}`...).
    pub args: Vec<String>,
    /// Where its releases are, to install it from.
    pub release: Option<Source>,
    /// The setting with a program it is also looked for beside.
    pub beside: Option<String>,
}

/// A firmware file a console needs (`console.firmware`): the name workspaces keep it under (`${firmware:<name>}`),
/// the file dialog's title, and the setting holding the usual file.
#[derive(Clone, Debug)]
pub struct Firmware {
    pub name: String,
    pub title: String,
    pub optional: bool,
    pub setting: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub description: String,
    /// The feature an extension pack turns on; none for a console's pack.
    pub feature: Option<String>,
    pub console_id: String,
    pub console_name: String,
    pub games: Vec<String>,
    pub firmware: Vec<Firmware>,
    pub emulators: Vec<Emulator>,
    pub manifest: Value,
    /// Its folder.
    pub dir: PathBuf,
    pub problems: Vec<String>,
}

fn text(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// What is wrong with a console.json or extension.json (nothing for a usable one), as the web build's server checks
/// the first.
pub fn problems(m: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if !m.is_object() {
        return vec!["The pack's manifest is not a JSON object.".into()];
    }
    if !valid_id(&text(m, "id")) {
        out.push("\"id\" is lowercase letters, digits and dashes (\"ps2\").".into());
    }
    if text(m, "name").is_empty() {
        out.push("\"name\" is the pack's name.".into());
    }
    let version = text(m, "version");
    let mut parts = version.split('.');
    if !(0..3).all(|_| {
        parts
            .next()
            .is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
    }) {
        out.push("\"version\" is a version like \"1.0.0\".".into());
    }
    if m.get("feature").is_some() {
        if !valid_id(&text(m, "feature")) {
            out.push("\"feature\" is the id of the feature it turns on (\"map-editor\").".into());
        }
        return out;
    }
    match m.get("console") {
        Some(c) if c.is_object() => {
            if !valid_id(&text(c, "id")) {
                out.push("\"console.id\" is the id emulators describe it with (\"ps2\").".into());
            }
            if text(c, "name").is_empty() {
                out.push("\"console.name\" is the console's name.".into());
            }
        }
        _ => out.push("\"console\" describes the console: {\"id\", \"name\", \"games\"}.".into()),
    }
    out
}

pub fn parse(m: Value, dir: PathBuf) -> Pack {
    let c = m.get("console").cloned().unwrap_or_default();
    let strings = |v: Option<&Value>| -> Vec<String> {
        v.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_owned))
            .collect()
    };
    Pack {
        id: text(&m, "id"),
        name: text(&m, "name"),
        version: text(&m, "version"),
        publisher: text(&m, "publisher"),
        description: text(&m, "description"),
        feature: Some(text(&m, "feature")).filter(|f| !f.is_empty()),
        console_id: text(&c, "id"),
        console_name: text(&c, "name"),
        games: strings(c.get("games")),
        firmware: c
            .get("firmware")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| {
                Some(Firmware {
                    name: f.get("name")?.as_str()?.to_owned(),
                    title: text(f, "title"),
                    optional: f.get("optional").and_then(Value::as_bool).unwrap_or(false),
                    setting: Some(text(f, "setting")).filter(|s| !s.is_empty()),
                })
            })
            .collect(),
        emulators: m
            .get("emulators")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|e| {
                Some(Emulator {
                    id: e.get("id")?.as_str()?.to_owned(),
                    name: text(e, "name"),
                    description: text(e, "description"),
                    programs: strings(e.get("programs")),
                    path_setting: Some(text(e, "pathSetting")).filter(|s| !s.is_empty()),
                    args: strings(e.get("args")),
                    release: e.get("release").and_then(Source::parse),
                    beside: None,
                })
            })
            .collect(),
        problems: problems(&m),
        manifest: m,
        dir,
    }
}

/// The packs Studio comes with: `packs/` beside the program, else in the checkout it was built from, else the ones
/// built into it.
pub fn repository_packs() -> PathBuf {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join("packs")));
    match beside.filter(|d| d.is_dir()) {
        Some(d) => d,
        None => Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .map(|repo| repo.join("packs"))
            .filter(|d| d.is_dir())
            .unwrap_or_else(|| super::shipped_packs::folder().to_owned()),
    }
}

/// Where the user's packs are installed (Install from Folder). Tests use the repository's.
pub fn packs_dir() -> PathBuf {
    if cfg!(test) {
        return repository_packs();
    }
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("CodeDesignerStudio")
        .join("packs")
}

/// The manifest of the pack in a folder: its file name and text.
fn manifest_in(folder: &Path) -> Option<(&'static str, String)> {
    MANIFESTS
        .into_iter()
        .find_map(|name| Some((name, std::fs::read_to_string(folder.join(name)).ok()?)))
}

/// The manifest's JSON. An extension.json without a feature is not taken for a console's.
fn manifest_json(file: &str, text: &str) -> Result<Value, String> {
    let mut m: Value =
        serde_json::from_str(text).map_err(|e| format!("{file} does not parse: {e}"))?;
    if file == "extension.json"
        && let Some(m) = m.as_object_mut()
    {
        m.entry("feature").or_insert(Value::Null);
    }
    Ok(m)
}

/// The installed packs, read once and again after an install or uninstall.
static INSTALLED: Mutex<Option<Vec<Arc<Pack>>>> = Mutex::new(None);

/// The repository's packs, then the user's: a user pack takes the place of the repository's with its id.
fn load() -> Vec<Arc<Pack>> {
    let mut list: Vec<Pack> = Vec::new();
    let user = packs_dir();
    let mut dirs = vec![repository_packs()];
    if user != dirs[0] {
        dirs.push(user);
    }
    for e in dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
    {
        let Some((file, text)) = manifest_in(&e.path()) else {
            continue;
        };
        let pack = match manifest_json(file, &text) {
            Ok(m) => parse(m, e.path()),
            Err(err) => {
                let mut p = parse(json!({}), e.path());
                p.id = e.file_name().to_string_lossy().into_owned();
                p.name = p.id.clone();
                p.problems = vec![err];
                p
            }
        };
        match list.iter().position(|p| p.id == pack.id) {
            Some(i) => list[i] = pack,
            None => list.push(pack),
        }
    }
    list.sort_by_key(|p| p.name.to_lowercase());
    list.into_iter().map(Arc::new).collect()
}

/// Every installed pack.
pub fn installed() -> Vec<Arc<Pack>> {
    let mut cache = INSTALLED.lock().unwrap();
    cache.get_or_insert_with(load).clone()
}

fn reload(cx: &mut App) {
    let list = load();
    *INSTALLED.lock().unwrap() = Some(list.clone());
    register_pack_settings(cx, &list);
    cx.refresh_windows();
}

pub fn packs(_: &App) -> Vec<Arc<Pack>> {
    installed()
}

// ── Extensions ──────────────────────────────────────────────────────────────

/// The features extension packs can turn on.
#[derive(Default)]
struct Features {
    known: Vec<&'static str>,
    /// The programs that come beside them, by feature.
    programs: Vec<(&'static str, Emulator)>,
}
impl gpui_kit::Global for Features {}

/// Says this build has a feature. It checks [`is_feature_on`] before it does anything.
pub fn register_feature(cx: &mut App, id: &'static str) {
    cx.default_global::<Features>().known.push(id);
}

/// Says a feature has a program of its own beside it, which its pack's page installs.
pub fn register_program(cx: &mut App, feature: &'static str, program: Emulator) {
    cx.default_global::<Features>()
        .programs
        .push((feature, program));
}

/// The programs a pack is for: a console's emulators, or those beside an extension's feature.
fn programs(cx: &App, p: &Pack) -> Vec<Emulator> {
    let Some(feature) = p.feature.as_deref() else {
        return p.emulators.clone();
    };
    cx.try_global::<Features>()
        .into_iter()
        .flat_map(|f| &f.programs)
        .filter(|(f, _)| *f == feature)
        .map(|(_, e)| e.clone())
        .collect()
}

/// Why an extension pack does nothing here: this Studio is without its feature.
fn missing_feature(cx: &App, p: &Pack) -> Option<String> {
    let id = p.feature.as_deref()?;
    let known = cx
        .try_global::<Features>()
        .is_some_and(|f| f.known.contains(&id));
    (!known).then(|| {
        format!(
            "This version of Studio does not have {}: update Studio to use it.",
            p.name
        )
    })
}

/// Whether an enabled pack turns a feature on.
pub fn is_feature_on(cx: &App, id: &str) -> bool {
    enabled(cx)
        .iter()
        .any(|p| p.feature.as_deref() == Some(id) && missing_feature(cx, p).is_none())
}

/// The pack for a console ("ps2"), if one is installed.
pub fn for_console(console: &str) -> Option<Arc<Pack>> {
    installed()
        .into_iter()
        .find(|p| p.console_id == console && p.problems.is_empty())
}

/// A file of a pack, by the path console.json names it with (never outside the pack).
pub fn read_file(pack: &Pack, rel: &str) -> Option<Vec<u8>> {
    let rel = Path::new(rel);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    std::fs::read(pack.dir.join(rel)).ok()
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            // Sources and build output are the pack's own business.
            if matches!(e.file_name().to_str(), Some("node_modules" | ".git")) {
                continue;
            }
            copy_dir(&e.path(), &target)?;
        } else {
            std::fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}

/// Puts a copy of `folder` at `target`. What was there goes only once the copy is complete, and comes back when the
/// copy cannot take its place (so installing the installed pack itself is safe too).
fn replace_dir(folder: &Path, target: &Path) -> Result<(), String> {
    let text = |e: std::io::Error| e.to_string();
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let (new, old) = (
        target.with_file_name(format!(".{name}.new")),
        target.with_file_name(format!(".{name}.old")),
    );
    // The copy would be copied into itself without end.
    if let (Ok(from), Some(Ok(to))) = (
        std::fs::canonicalize(folder),
        target.parent().map(std::fs::canonicalize),
    ) && to.starts_with(&from)
    {
        return Err(format!(
            "{} holds the installed packs: it is not a pack.",
            folder.display()
        ));
    }
    // Left by an installation that was cut short.
    for left in [&new, &old] {
        if left.exists() {
            std::fs::remove_dir_all(left).map_err(text)?;
        }
    }
    if let Err(e) = copy_dir(folder, &new) {
        let _ = std::fs::remove_dir_all(&new);
        return Err(text(e));
    }
    let replaces = target.exists();
    if replaces && let Err(e) = std::fs::rename(target, &old) {
        let _ = std::fs::remove_dir_all(&new);
        return Err(format!(
            "The installed pack is in use and was kept ({e}). Close what uses its files, then install again."
        ));
    }
    if let Err(e) = std::fs::rename(&new, target) {
        if replaces {
            let _ = std::fs::rename(&old, target);
        }
        let _ = std::fs::remove_dir_all(&new);
        return Err(text(e));
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// Installs the pack in `folder` (its manifest checked first), in place of an installed one with its id.
pub fn install_from(folder: &Path, cx: &mut App) -> Result<String, String> {
    let (file, text) = manifest_in(folder).ok_or_else(|| {
        format!(
            "{} has no console.json or extension.json: it is not a pack.",
            folder.display()
        )
    })?;
    let m = manifest_json(file, &text)?;
    if let Some(problem) = problems(&m).into_iter().next() {
        return Err(problem);
    }
    let id = text_of(&m, "id");
    let target = packs_dir().join(&id);
    let _ = std::fs::create_dir_all(packs_dir());
    replace_dir(folder, &target)?;
    reload(cx);
    Ok(format!(
        "Installed {} {}.",
        text_of(&m, "name"),
        text_of(&m, "version")
    ))
}

pub fn uninstall(id: &str, cx: &mut App) -> Result<(), String> {
    let target = packs_dir().join(id);
    if manifest_in(&target).is_none() {
        return Err(format!("{id} is not installed."));
    }
    std::fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
    reload(cx);
    Ok(())
}

fn text_of(v: &Value, k: &str) -> String {
    text(v, k)
}

pub fn is_enabled(cx: &App, id: &str) -> bool {
    !configuration::get(cx, DISABLED)
        .as_array()
        .is_some_and(|a| a.iter().any(|v| v.as_str() == Some(id)))
}

fn set_enabled(cx: &mut App, id: &str, enabled: bool) {
    let mut ids: Vec<String> = configuration::get(cx, DISABLED)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .filter(|v| v != id)
        .collect();
    if !enabled {
        ids.push(id.to_owned());
    }
    ids.sort();
    configuration::update(cx, DISABLED, json!(ids));
}

/// The packs that count: enabled, and without problems.
fn enabled(cx: &App) -> Vec<Arc<Pack>> {
    packs(cx)
        .into_iter()
        .filter(|p| p.problems.is_empty() && is_enabled(cx, &p.id))
        .collect()
}

/// The consoles' packs that count.
pub fn active(cx: &App) -> Vec<Arc<Pack>> {
    let mut list = enabled(cx);
    list.retain(|p| p.feature.is_none());
    list
}

/// Whether a file name fits a pattern with * and ?, in any case.
pub fn glob_matches(pattern: &str, name: &str) -> bool {
    fn fits(pattern: &[char], name: &[char]) -> bool {
        match pattern.split_first() {
            None => name.is_empty(),
            Some(('*', rest)) => (0..=name.len()).any(|n| fits(rest, &name[n..])),
            Some((c, rest)) => name
                .split_first()
                .is_some_and(|(n, name)| (*c == '?' || c == n) && fits(rest, name)),
        }
    }
    let chars = |s: &str| s.to_lowercase().chars().collect::<Vec<_>>();
    fits(&chars(pattern), &chars(name))
}

/// The editor a pack's `contributes.fileEditors` give a file or folder, when Studio has it.
fn pack_editor(cx: &App, path: &Path, folder: bool) -> Option<EditorInput> {
    let name = path.file_name()?.to_string_lossy();
    enabled(cx).iter().find_map(|p| {
        p.manifest["contributes"]["fileEditors"]
            .as_array()?
            .iter()
            .filter(|f| !folder || f["folders"].as_bool() == Some(true))
            .filter(|f| glob_matches(&text(f, "pattern"), &name))
            .find_map(|f| contributions::named_editor(cx, &text(f, "editor")))
            .map(|input| input(path))
    })
}

/// Where an emulator is: its own setting's path, else console.emulatorPaths.
pub fn emulator_path(cx: &App, e: &Emulator) -> String {
    match &e.path_setting {
        Some(key) => configuration::get_string(cx, key).to_string(),
        None => configuration::get(cx, EMULATOR_PATHS)
            .get(&e.id)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    }
}

/// Where an emulator is to be run from: its path when the program is there, else where Studio finds it (an
/// emulator moved to its bin folder), else its path as set.
pub fn effective_path(cx: &App, e: &Emulator) -> String {
    let set = emulator_path(cx, e);
    if !set.trim().is_empty() && Path::new(&set).is_file() {
        return set;
    }
    let beside = e.beside.as_ref().and_then(|key| {
        let other = configuration::get_string(cx, key).to_string();
        let dir = Path::new(&other).parent()?.to_owned();
        e.programs.iter().map(|p| dir.join(p)).find(|p| p.is_file())
    });
    beside
        .map_or_else(|| detect(e), |p| vec![p])
        .into_iter()
        .next()
        .map(|p| p.display().to_string())
        .unwrap_or(set)
}

pub fn set_emulator_path(cx: &mut App, e: &Emulator, path: String) {
    match &e.path_setting {
        Some(key) => configuration::update(cx, key, json!(path)),
        None => {
            let mut paths = configuration::get(cx, EMULATOR_PATHS);
            if !paths.is_object() {
                paths = json!({});
            }
            paths[&e.id] = json!(path);
            configuration::update(cx, EMULATOR_PATHS, paths);
        }
    }
}

/// The launch configurations the enabled pack for `console` ("nds") writes (not those made for its other
/// emulators: a script's compiler is found from these), filled as [`launch_configurations`] fills them.
pub fn launch_configurations_for(cx: &App, console: &str) -> Vec<Value> {
    let ids: Vec<String> = active(cx)
        .iter()
        .filter(|p| p.console_id == console)
        .map(|p| p.id.clone())
        .collect();
    let mut out = Vec::new();
    for p in active(cx).iter().filter(|p| ids.contains(&p.id)) {
        out.extend(fill_configurations(cx, p, declared_configurations(p)));
    }
    out
}

/// Every enabled pack's launch configurations (their raw JSON), `${emulator:<id>}` filled with that emulator's path.
pub fn launch_configurations(cx: &App) -> Vec<Value> {
    active(cx)
        .iter()
        .flat_map(|p| fill_configurations(cx, p, declared_configurations(p)))
        .collect()
}

/// A configuration for each emulator that is on this machine and that its pack writes none for (PX86, once it is
/// installed), so every emulator can be started.
pub fn made_configurations(cx: &App) -> Vec<Value> {
    let mut out = Vec::new();
    for p in active(cx) {
        let made = p
            .emulators
            .iter()
            .filter(|e| emulator_state(cx, e) == "found")
            .filter_map(|e| made_configuration(&p, e))
            .collect();
        out.extend(fill_configurations(cx, &p, made));
    }
    out
}

fn declared_configurations(p: &Pack) -> Vec<Value> {
    p.manifest["contributes"]["launchConfigurations"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

/// Whether a configuration starts `e`.
fn starts(config: &Value, e: &Emulator) -> bool {
    let program = config["program"].as_str().unwrap_or_default();
    program.contains(&format!("${{emulator:{}}}", e.id))
        || e.path_setting
            .as_ref()
            .is_some_and(|key| program.contains(&format!("${{config:{key}}}")))
}

/// How to start `e` with a game the user picks, from the arguments a workspace starts it with. None when its pack
/// has a configuration for it, or does not say how it starts.
fn made_configuration(p: &Pack, e: &Emulator) -> Option<Value> {
    if e.args.is_empty() || declared_configurations(p).iter().any(|c| starts(c, e)) {
        return None;
    }
    let types: Vec<String> = p.games.iter().map(|g| format!(".{g}")).collect();
    let mut title = format!("Choose a {} game", p.console_name);
    if !types.is_empty() {
        title.push_str(&format!(" ({})", types.join(", ")));
    }
    let args: Vec<String> = e
        .args
        .iter()
        .map(|a| {
            let mut a = a.replace("${game}", &format!("${{pickFile:{title}}}"));
            for f in &p.firmware {
                let file = f
                    .setting
                    .as_ref()
                    .map(|key| format!("${{config:{key}}}"))
                    .unwrap_or_default();
                a = a.replace(&format!("${{firmware:{}}}", f.name), &file);
                if f.name == "bios" || f.name == "nvram" {
                    a = a.replace(&format!("${{{}}}", f.name), &file);
                }
            }
            a
        })
        .collect();
    Some(json!({
        "name": format!("{}: {} game", e.name, p.console_name),
        "program": format!("${{emulator:{}}}", e.id),
        "args": args,
    }))
}

/// The name of the configuration that starts `e`: its pack's first for it, else the one made for it.
fn configuration_name(p: &Pack, e: &Emulator) -> Option<String> {
    declared_configurations(p)
        .into_iter()
        .find(|c| starts(c, e))
        .or_else(|| made_configuration(p, e))
        .map(|c| text(&c, "name"))
}

/// The console a pack's launch configuration is for, by its name; empty when no enabled pack has it.
pub fn console_of_configuration(cx: &App, name: &str) -> String {
    active(cx)
        .iter()
        .find(|p| {
            let made = p.emulators.iter().filter_map(|e| made_configuration(p, e));
            declared_configurations(p)
                .into_iter()
                .chain(made)
                .any(|c| c["name"].as_str() == Some(name))
        })
        .map(|p| p.console_id.clone())
        .unwrap_or_default()
}

fn fill_configurations(cx: &App, p: &Pack, list: Vec<Value>) -> Vec<Value> {
    let mut out = Vec::new();
    {
        for mut config in list {
            if let Some(program) = config
                .get("program")
                .and_then(Value::as_str)
                .map(str::to_owned)
            {
                let mut filled = program.clone();
                for e in &p.emulators {
                    let path = effective_path(cx, e);
                    filled = filled.replace(&format!("${{emulator:{}}}", e.id), &path);
                    // An emulator with a setting of its own: its found copy when the setting's path is gone.
                    if let Some(key) = &e.path_setting {
                        filled = filled.replace(&format!("${{config:{key}}}"), &path);
                    }
                }
                config["program"] = json!(filled);
            }
            out.push(config);
        }
    }
    out
}

/// Where an emulator already is on this machine, best first: Studio's own install of it, the folder of its name on
/// the desktop (`Desktop\NdsEmulator\bin\nds.exe`, where these emulators are built to), where its own setup puts it, then PATH.
pub fn detect(e: &Emulator) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if p.is_file()
            && !found.iter().any(|f| {
                f.to_string_lossy()
                    .eq_ignore_ascii_case(&p.to_string_lossy())
            })
        {
            found.push(p);
        }
    };
    let appdata = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default());
    if let Ok(text) = std::fs::read_to_string(
        appdata
            .join("CodeDesignerStudio")
            .join("emulators")
            .join(&e.id)
            .join("installed.json"),
    ) && let Ok(v) = serde_json::from_str::<Value>(&text)
        && let Some(program) = v.get("program").and_then(Value::as_str)
    {
        add(PathBuf::from(program));
    }
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default());
    let folder: String = e
        .name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    for program in &e.programs {
        for dir in [home.join("Desktop").join(&folder), home.join(&folder)] {
            add(dir.join("bin").join(program));
            add(dir.join(program));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            let programs = PathBuf::from(local).join("Programs");
            add(programs.join(&folder).join(program));
        }
    }
    for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
        for program in &e.programs {
            add(dir.join(program));
        }
    }
    found
}

/// Whether an emulator's program is where its path says: found, missing, or no path yet.
fn emulator_state(cx: &App, e: &Emulator) -> &'static str {
    let path = effective_path(cx, e);
    if path.trim().is_empty() {
        "unset"
    } else if std::path::Path::new(&path).is_file() {
        "found"
    } else {
        "missing"
    }
}

/// One line on where a console stands: disabled, ready, or what it needs.
fn status(cx: &App, p: &Pack) -> (String, bool) {
    if let Some(problem) = p.problems.first() {
        return (problem.clone(), false);
    }
    if let Some(problem) = missing_feature(cx, p) {
        return (problem, false);
    }
    if !is_enabled(cx, &p.id) {
        return ("Disabled".into(), false);
    }
    if p.feature.is_some() {
        return ("Enabled".into(), true);
    }
    let ready: Vec<&str> = p
        .emulators
        .iter()
        .filter(|e| emulator_state(cx, e) == "found")
        .map(|e| e.name.as_str())
        .collect();
    if !ready.is_empty() {
        return (format!("Ready: {}", ready.join(", ")), true);
    }
    if p.emulators.is_empty() {
        return ("No emulator".into(), false);
    }
    (
        format!(
            "Needs an emulator: {}",
            p.emulators
                .iter()
                .map(|e| e.name.as_str())
                .collect::<Vec<_>>()
                .join(" or ")
        ),
        false,
    )
}

// ── Releases ────────────────────────────────────────────────────────────────

/// Asks for the newest releases of every pack's programs: those not asked about lately, or all.
fn check_releases(all: bool, cx: &mut App) {
    if !all && !configuration::get_bool(cx, CHECK_RELEASES) {
        return;
    }
    let sources = packs(cx)
        .iter()
        .flat_map(|p| programs(cx, p))
        .filter_map(|e| Some((e.release?, e.programs.into_iter().next()?)))
        .collect();
    releases::check(sources, all, cx);
}

/// What Install or Update would put in: the newest release, unless Studio's own copy is it already.
fn offered(cx: &App, e: &Emulator) -> Option<releases::Release> {
    let Some(Newest::Release(r)) = releases::known(cx, e.release.as_ref()?).newest else {
        return None;
    };
    releases::installed(&e.id)
        .is_none_or(|i| releases::is_newer(&r.tag, &i.version))
        .then_some(r)
}

/// Installs a program's newest release, and uses it unless its path is a copy of the user's own.
fn install_release(e: Emulator, cx: &mut App) {
    let (Some(release), Some(program)) = (offered(cx, &e), e.programs.first().cloned()) else {
        return;
    };
    let (id, name) = (e.id.clone(), e.name.clone());
    let done = move |i: &releases::Installed, cx: &mut App| {
        let path = emulator_path(cx, &e);
        let empty = path.trim().is_empty();
        // Without a setting of its own, a program with no path is found where it was installed.
        let unset = empty && e.path_setting.is_some();
        let gone = !empty && !Path::new(&path).is_file();
        if unset || gone || releases::is_ours(&e.id, &path) {
            set_emulator_path(cx, &e, i.program.display().to_string());
        }
    };
    releases::install(id, name, program, release, done, cx);
}

fn uninstall_release(e: Emulator, window: &mut Window, cx: &mut App) {
    let answer = crate::platform::dialogs::prompt(
        window,
        cx,
        gpui_kit::PromptLevel::Warning,
        &format!("Uninstall {}?", e.name),
        Some(
            "Every console that uses it loses it. What it saved in its own folder is kept, and is there again when you install it.",
        ),
        &["Uninstall", "Cancel"],
    );
    cx.spawn(async move |cx| {
        if answer.await != Ok(0) {
            return;
        }
        cx.update(|cx| {
            let line = match releases::uninstall(&e.id, &e.name) {
                Ok(_) => {
                    if releases::is_ours(&e.id, &emulator_path(cx, &e)) {
                        set_emulator_path(cx, &e, String::new());
                    }
                    format!("Uninstalled {}.", e.name)
                }
                Err(why) => format!("[error] Uninstalling {}: {why}", e.name),
            };
            crate::platform::output::log(cx, line);
            cx.refresh_windows();
        });
    })
    .detach();
}

/// What is known of a program's releases, in a line: the installed version and the newest.
fn release_line(cx: &App, e: &Emulator, source: &Source) -> String {
    let known = releases::known(cx, source);
    let ours = releases::installed(&e.id);
    let newest = match &known.newest {
        Some(Newest::Release(r)) => match &ours {
            Some(i) if !releases::is_newer(&r.tag, &i.version) => "it is the newest release".into(),
            _ => format!(
                "newest release: {} ({} MB)",
                r.tag,
                r.size.div_ceil(1_000_000)
            ),
        },
        Some(Newest::Nothing) => "no release yet".into(),
        Some(Newest::NoFile(tag)) => {
            format!("release {tag} has no file to install on this PC")
        }
        None if known.checking => "looking for its newest release…".into(),
        None if known.error.is_some() => String::new(),
        None => "its releases were not looked up".into(),
    };
    let here = match &ours {
        Some(i) => format!("Installed: {}", i.version),
        None if emulator_state(cx, e) == "found" => "Your own copy".into(),
        None => "Not installed".into(),
    };
    [here, newest, known.error.unwrap_or_default()]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// A pack's Install or Update in the list: an update of a program Studio installed, else what a console without an
/// emulator can get. With several to choose from, the pack's page.
fn list_button(cx: &App, p: &Pack, ready: bool) -> Option<gpui_kit::Stateful<gpui_kit::Div>> {
    let of_pack = programs(cx, p);
    if let Some(doing) = of_pack.iter().find_map(|e| releases::progress(cx, &e.id)) {
        return Some(
            div()
                .id(SharedString::from(format!("release-{}", p.id)))
                .text_size(px(12.))
                .text_color(theme::description_foreground())
                .child(doing),
        );
    }
    let mut can: Vec<Emulator> = of_pack
        .into_iter()
        .filter(|e| offered(cx, e).is_some())
        .collect();
    let updates = can.iter().any(|e| releases::installed(&e.id).is_some());
    if updates {
        can.retain(|e| releases::installed(&e.id).is_some());
    } else if ready && p.feature.is_none() {
        return None;
    } else {
        // An extension's program that is already here.
        can.retain(|e| emulator_state(cx, e) != "found");
    }
    let first = can.first()?.clone();
    let (label, alone, id) = (
        if updates { "Update" } else { "Install" },
        can.len() == 1,
        p.id.clone(),
    );
    Some(
        button(format!("release-{}", p.id), label, true)
            .text_size(px(12.))
            .py(px(2.))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                if alone {
                    install_release(first.clone(), cx);
                } else {
                    open_details(&id, window, cx);
                }
            }),
    )
}

fn choose_emulator(e: Emulator, cx: &mut App) {
    let picked = crate::platform::dialogs::prompt_for_paths(
        cx,
        gpui_kit::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(format!("Where is {}?", e.name).into()),
        },
    );
    cx.spawn(async move |cx| {
        if let Ok(Ok(Some(paths))) = picked.await
            && let Some(path) = paths.into_iter().next()
        {
            cx.update(|cx| set_emulator_path(cx, &e, path.display().to_string()));
        }
    })
    .detach();
}

fn open_details(id: &str, window: &mut Window, cx: &mut App) {
    let pack = packs(cx).into_iter().find(|p| p.id == id);
    let name = pack.as_ref().map_or(id, |p| &p.name).to_owned();
    let extension = pack.is_some_and(|p| p.feature.is_some());
    let input = EditorInput {
        type_id: DETAILS,
        resource: format!("pack:{id}").into(),
        title: name.into(),
        icon: if extension {
            icons::EXTENSIONS
        } else {
            icons::GAME
        },
        description: Some(
            if extension {
                "Extension pack"
            } else {
                "Console pack"
            }
            .into(),
        ),
    };
    crate::workbench::editors::open_editor(input, true, window, cx);
}

fn pack_menu(
    menu: gpui_kit::component::menu::PopupMenu,
    p: &Pack,
    enabled: bool,
) -> gpui_kit::component::menu::PopupMenu {
    let (id, id2) = (p.id.clone(), p.id.clone());
    let mut menu = menu
        .item(
            PopupMenuItem::new("Show Details")
                .on_click(move |_, window, cx| open_details(&id, window, cx)),
        )
        .separator()
        .item(
            PopupMenuItem::new(if enabled { "Disable" } else { "Enable" }).on_click(
                move |_, _, cx| {
                    set_enabled(cx, &id2, !enabled);
                    cx.refresh_windows();
                },
            ),
        );
    if !p.emulators.is_empty() {
        menu = menu.separator();
    }
    for e in &p.emulators {
        let e = e.clone();
        menu = menu.item(
            PopupMenuItem::new(format!("Set {} Path…", e.name))
                .disabled(!enabled)
                .on_click(move |_, _, cx| choose_emulator(e.clone(), cx)),
        );
    }
    menu
}

/// The Consoles view: a row per pack.
fn render_list(_: &mut Window, cx: &mut App) -> AnyElement {
    cx.defer(|cx| check_releases(false, cx));
    let mut list = div().flex().flex_col().py(px(2.));
    if packs(cx).is_empty() {
        return list
            .child(
                div()
                    .px(px(20.))
                    .py(px(6.))
                    .line_height(relative(1.5))
                    .text_color(theme::description_foreground())
                    .child("No packs found: the repository's packs/ folder is missing. A pack is a folder with a console.json or an extension.json; install one with Install from Folder (the + above)."),
            )
            .into_any_element();
    }
    let (extensions, consoles): (Vec<_>, Vec<_>) =
        packs(cx).into_iter().partition(|p| p.feature.is_some());
    let first_extension = extensions.first().map(|p| p.id.clone());
    for p in consoles.into_iter().chain(extensions) {
        if first_extension.as_ref() == Some(&p.id) {
            list = list.child(
                div()
                    .px(px(12.))
                    .pt(px(10.))
                    .pb(px(2.))
                    .text_size(px(11.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme::description_foreground())
                    .child("EXTENSIONS"),
            );
        }
        let enabled = is_enabled(cx, &p.id);
        let (line, ready) = status(cx, &p);
        let broken = !p.problems.is_empty() || missing_feature(cx, &p).is_some();
        let (id, menu_pack) = (p.id.clone(), p.clone());
        list = list.child(
            div()
                .id(SharedString::from(format!("pack-{}", p.id)))
                .flex()
                .items_start()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::toolbar_hover()))
                .when(!enabled || broken, |d| d.opacity(0.55))
                .child(div().pt(px(2.)).child(icon(
                    if broken {
                        icons::WARNING
                    } else if p.feature.is_some() {
                        icons::EXTENSIONS
                    } else {
                        icons::GAME
                    },
                    px(18.),
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(p.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_color(theme::description_foreground())
                                        .child(p.version.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .truncate()
                                .text_color(if ready {
                                    rgb(0x89d185)
                                } else {
                                    theme::description_foreground()
                                })
                                .child(line),
                        ),
                )
                .when(enabled && !broken, |d| {
                    d.children(list_button(cx, &p, ready).map(|b| b.flex_none()))
                })
                .on_click(move |_, window, cx| open_details(&id, window, cx))
                .context_menu(move |menu, _, cx| {
                    pack_menu(menu, &menu_pack, is_enabled(cx, &menu_pack.id))
                }),
        );
    }
    list.into_any_element()
}

// ── The details page ────────────────────────────────────────────────────────

fn button(
    id: impl Into<SharedString>,
    label: &'static str,
    primary: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(gpui_kit::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .px(px(11.))
        .py(px(4.))
        .rounded(px(2.))
        .cursor_pointer()
        .when(primary, |d| {
            d.bg(theme::button_bg())
                .text_color(theme::button_fg())
                .hover(|s| s.bg(theme::button_hover()))
        })
        .when(!primary, |d| {
            d.bg(theme::input_bg())
                .hover(|s| s.bg(theme::dropdown_border()))
        })
        .child(label)
}

pub struct PackDetails {
    focus: FocusHandle,
    id: String,
}

impl Focusable for PackDetails {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PackDetails {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cx.defer(|cx| check_releases(false, cx));
        let page = div()
            .id("pack-details")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .bg(theme::editor_bg());
        let Some(p) = packs(cx).into_iter().find(|p| p.id == self.id) else {
            return page
                .child(div().p(px(20.)).child("This pack is not installed."))
                .into_any_element();
        };
        let enabled = is_enabled(cx, &p.id);
        let uninstall_id = p.id.clone();
        // Only a pack the user installed can be uninstalled; the repository's are turned off with Disable.
        let user_pack = p.dir.starts_with(packs_dir());
        let muted = |t: String| div().text_color(theme::description_foreground()).child(t);
        let heading = |t: &'static str| {
            div()
                .mt(px(18.))
                .mb(px(6.))
                .text_size(px(15.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(t)
        };
        let id = p.id.clone();
        let mut body = div().max_w(px(820.)).px(px(32.)).py(px(24.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(16.))
                .child(
                    icon(
                        if p.feature.is_some() {
                            icons::EXTENSIONS
                        } else {
                            icons::GAME
                        },
                        px(48.),
                    )
                    .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .items_baseline()
                                .child(div().text_size(px(24.)).child(p.name.clone()))
                                .child(muted(format!("v{}", p.version))),
                        )
                        .child(muted(format!(
                            "{}{}",
                            if p.publisher.is_empty() {
                                String::new()
                            } else {
                                format!("{} · ", p.publisher)
                            },
                            p.dir.display()
                        )))
                        .child(
                            div()
                                .line_height(relative(1.5))
                                .child(p.description.clone()),
                        )
                        .child(
                            div()
                                .pt(px(6.))
                                .flex()
                                .gap(px(6.))
                                .child(
                                    button(
                                        "pack-enable",
                                        if enabled { "Disable" } else { "Enable" },
                                        !enabled,
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            set_enabled(cx, &id, !enabled);
                                            cx.refresh_windows();
                                        },
                                    ),
                                )
                                .when(user_pack, |d| {
                                    d.child(button("pack-uninstall", "Uninstall", false).on_click(
                                        move |_, _, cx| {
                                            if let Err(e) = uninstall(&uninstall_id, cx) {
                                                crate::platform::output::log(
                                                    cx,
                                                    format!("[error] Uninstall: {e}"),
                                                );
                                            }
                                        },
                                    ))
                                }),
                        ),
                ),
        );
        for problem in p.problems.iter().chain(&missing_feature(cx, &p)) {
            body = body.child(
                div()
                    .mt(px(10.))
                    .text_color(rgb(0xf48771))
                    .child(problem.clone()),
            );
        }
        if p.feature.is_none() {
            body = body
                .child(heading("Console"))
                .child(div().child(format!("{} ({})", p.console_name, p.console_id)))
                .when(!p.games.is_empty(), |d| {
                    d.child(muted(format!("Games: {}", p.games.join(", "))))
                })
                .child(heading("Emulators"));
            if p.emulators.is_empty() {
                body = body.child(muted("None declared.".into()));
            }
        }
        let programs = programs(cx, &p);
        if p.feature.is_some() && !programs.is_empty() {
            body = body.child(heading("Program"));
        }
        for e in &programs {
            let state = emulator_state(cx, e);
            let set_path = emulator_path(cx, e);
            let path = effective_path(cx, e);
            // Run from a copy Studio found, not where its path says: offer to keep that path.
            let found = (state == "found" && path != set_path).then(|| PathBuf::from(&path));
            let set = e.clone();
            // Studio starts it: an emulator, or a program with a setting for its path.
            let started = p.feature.is_none() || e.path_setting.is_some();
            let mut info = div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(e.name.clone()),
                )
                .when(!e.description.is_empty(), |d| {
                    d.child(muted(e.description.clone()))
                })
                .when(!e.programs.is_empty(), |d| {
                    d.child(muted(format!("Usually {}", e.programs.join(" or "))))
                })
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(12.))
                        .text_color(match state {
                            "found" => rgb(0x89d185),
                            "missing" => rgb(0xf48771),
                            _ => theme::description_foreground(),
                        })
                        .child(match state {
                            "unset" => "No path set".to_owned(),
                            "missing" => format!("Not found: {path}"),
                            _ => path.clone(),
                        }),
                );
            if found
                .as_ref()
                .is_some_and(|f| started && !releases::is_ours(&e.id, &f.to_string_lossy()))
            {
                info = info.child(muted(if set_path.trim().is_empty() {
                    "Found here: no path is set yet.".to_owned()
                } else {
                    format!("Found here: its path, {set_path}, is gone.")
                }));
            }
            let mut buttons = div().flex().flex_none().gap(px(6.));
            // The entry of Start Emulator… for it, here too.
            if let Some(name) = configuration_name(&p, e)
                .filter(|_| enabled && state == "found" && p.feature.is_none())
                .filter(|name| super::console::has_configuration(cx, name))
            {
                buttons =
                    buttons.child(button(format!("start-{}", e.id), "Start…", true).on_click(
                        move |_, window, cx| {
                            super::console::start_configuration_named(&name, window, cx)
                        },
                    ));
            }
            if let Some(source) = &e.release {
                let known = releases::known(cx, source);
                let ours = releases::installed(&e.id);
                let (address, label) = match &known.newest {
                    Some(Newest::Release(r)) => (
                        format!("{}/releases/tag/{}", source.page(), r.tag),
                        "Release Notes",
                    ),
                    _ => (source.page(), "Repository"),
                };
                info = info.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .child(muted(release_line(cx, e, source)))
                        .child(
                            div()
                                .id(SharedString::from(format!("page-{}", e.id)))
                                .cursor_pointer()
                                .text_color(theme::text_link())
                                .hover(|s| s.underline())
                                .child(label)
                                .on_click(move |_, _, cx| cx.open_url(&address)),
                        ),
                );
                if let Some(doing) = releases::progress(cx, &e.id) {
                    buttons = buttons.child(muted(doing).py(px(4.)));
                } else {
                    if offered(cx, e).is_some() {
                        let get = e.clone();
                        let label = if ours.is_some() { "Update" } else { "Install" };
                        buttons = buttons.child(
                            button(
                                format!("install-{}", e.id),
                                label,
                                ours.is_some() || state != "found",
                            )
                            .on_click(move |_, _, cx| install_release(get.clone(), cx)),
                        );
                    }
                    if let Some(i) = ours {
                        // A copy of the user's own is used: the installed one can take its place.
                        if started && !releases::is_ours(&e.id, &path) {
                            let own = e.clone();
                            buttons = buttons.child(
                                button(format!("ours-{}", e.id), "Use Installed", false).on_click(
                                    move |_, _, cx| {
                                        let program = i.program.display().to_string();
                                        set_emulator_path(cx, &own, program);
                                        cx.refresh_windows();
                                    },
                                ),
                            );
                        }
                        let gone = e.clone();
                        buttons = buttons.child(
                            button(format!("uninstall-{}", e.id), "Uninstall", false).on_click(
                                move |_, window, cx| uninstall_release(gone.clone(), window, cx),
                            ),
                        );
                    }
                }
            }
            if let Some(f) =
                found.filter(|f| started && !releases::is_ours(&e.id, &f.to_string_lossy()))
            {
                let use_it = e.clone();
                buttons = buttons.child(button(format!("use-{}", e.id), "Use It", true).on_click(
                    move |_, _, cx| {
                        set_emulator_path(cx, &use_it, f.display().to_string());
                        cx.refresh_windows();
                    },
                ));
            }
            if started {
                buttons = buttons.child(
                    button(format!("set-{}", e.id), "Set Path…", false)
                        .on_click(move |_, _, cx| choose_emulator(set.clone(), cx)),
                );
            }
            body = body.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .py(px(6.))
                    .child(info)
                    .child(buttons),
            );
        }
        let contributes = &p.manifest["contributes"];
        let mut launch = declared_configurations(&p);
        launch.extend(
            p.emulators
                .iter()
                .filter(|e| emulator_state(cx, e) == "found")
                .filter_map(|e| made_configuration(&p, e)),
        );
        if !launch.is_empty() {
            body = body.child(heading("Launch configurations"));
            for l in launch {
                body = body.child(
                    div().py(px(2.)).child(text(&l, "name")).child(
                        muted(text(&l, "program"))
                            .font_family(theme::MONO_FONT)
                            .text_size(px(12.)),
                    ),
                );
            }
        }
        if let Some(props) = contributes["configuration"]["properties"].as_object() {
            body = body.child(heading("Settings"));
            for (key, s) in props {
                body = body.child(
                    div()
                        .py(px(2.))
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(12.))
                                .child(key.clone()),
                        )
                        .child(muted(text(s, "description"))),
                );
            }
        }
        let names = |k: &str, f: &str| -> Vec<String> {
            contributes[k]
                .as_array()
                .into_iter()
                .flatten()
                .map(|v| text(v, f))
                .filter(|t| !t.is_empty())
                .collect()
        };
        for (title, list) in [
            ("Controllers", names("controllers", "name")),
            ("Cheat formats", names("cheatFormats", "name")),
            ("File editors", names("fileEditors", "pattern")),
            ("Hardware maps", names("hardwareMaps", "file")),
        ] {
            if !list.is_empty() {
                body = body
                    .child(heading(title))
                    .child(div().child(list.join(", ")));
            }
        }
        if let Some(main) = p.manifest.get("main").and_then(Value::as_str) {
            body = body.child(heading("Script")).child(muted(format!(
                "{main} adds editors and tools in Code Designer Studio Legacy; this workbench uses the pack's console.json."
            )));
        }
        page.child(body).into_any_element()
    }
}

/// The Settings section every pack's settings sit under, with the emulators' General Settings: "Emulators" (the web
/// build's `PACKS_SETTINGS_SECTION`).
pub const EMULATORS_SECTION: &str = "packs";

/// A pack's settings (`properties` of its `contributes.configuration`, or of one of its `sections`), as VS Code
/// declares settings; keys `registered` already has are left out.
fn settings_from(
    props: &serde_json::Map<String, Value>,
    registered: &dyn Fn(&str) -> bool,
) -> Vec<Setting> {
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let mut settings: Vec<Setting> = Vec::new();
    for (key, s) in props {
        if registered(key) {
            continue;
        }
        let kind = match s.get("type").and_then(Value::as_str) {
            Some("boolean") => Kind::Boolean,
            Some("number" | "integer") => Kind::Number {
                min: s["minimum"].as_f64(),
                max: s["maximum"].as_f64(),
                integer: s["type"] == "integer",
            },
            Some("string") if s.get("enum").is_some() => {
                let descriptions = s["enumDescriptions"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                Kind::Enum(
                    s["enum"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .enumerate()
                        .filter_map(|(i, v)| {
                            Some((
                                leak(v.as_str()?.to_owned()),
                                descriptions
                                    .get(i)
                                    .and_then(Value::as_str)
                                    .filter(|d| !d.is_empty())
                                    .map(|d| leak(d.to_owned())),
                            ))
                        })
                        .collect(),
                )
            }
            Some("string") => Kind::String,
            _ => Kind::Json,
        };
        let mut setting = Setting::new(
            leak(key.clone()),
            kind,
            s.get("default").cloned().unwrap_or(Value::Null),
            leak(text(s, "description")),
        )
        .order(s["order"].as_f64().unwrap_or(0.) as i32);
        if s["common"].as_bool() == Some(true) {
            setting = setting.common();
        }
        match s["path"].as_str() {
            Some("file") => setting = setting.browse(Browse::File),
            Some("folder") => setting = setting.browse(Browse::Folder),
            _ => {}
        }
        let example = text(s, "example");
        if !example.is_empty() {
            setting = setting.example(leak(example));
        }
        settings.push(setting);
    }
    settings
}

/// A pack's Settings sections: its own (`contributes.configuration`: its title, else the pack's name) under
/// `under` (Emulators, for a console), and each of its `sections` ({id, title, order, properties}) under that one, as `pack.<id>.<section>`.
fn pack_sections(
    pack_id: &str,
    pack_name: &str,
    manifest: &Value,
    order: i32,
    under: Option<&'static str>,
    registered: &dyn Fn(&str) -> bool,
) -> Vec<Section> {
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let config = &manifest["contributes"]["configuration"];
    if !config.is_object() {
        return Vec::new();
    }
    let id = leak(format!("pack.{pack_id}"));
    let title = Some(text(config, "title"))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| pack_name.to_owned());
    let own = config["properties"]
        .as_object()
        .map(|p| settings_from(p, registered))
        .unwrap_or_default();
    let mut out = vec![Section {
        id,
        title: leak(title),
        order,
        settings: own,
        parent: under,
    }];
    for (i, sub) in config["sections"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let settings = sub["properties"]
            .as_object()
            .map(|p| settings_from(p, registered))
            .unwrap_or_default();
        let name = text(sub, "id");
        if settings.is_empty() || name.is_empty() {
            continue;
        }
        out.push(Section {
            id: leak(format!("{id}.{name}")),
            title: leak(
                Some(text(sub, "title"))
                    .filter(|t| !t.is_empty())
                    .unwrap_or(name),
            ),
            order: sub["order"].as_i64().unwrap_or(i as i64) as i32,
            settings,
            parent: Some(id),
        });
    }
    // A pack with sub-sections keeps its own entry to hold them, settings of its own or not.
    if out.len() == 1 && out[0].settings.is_empty() {
        return Vec::new();
    }
    out
}

/// Every pack's settings: a console's under Emulators in Settings, an extension's in a section of its own.
fn register_pack_settings(cx: &mut App, list: &[Arc<Pack>]) {
    for (order, p) in list.iter().enumerate() {
        // Settings Studio registers itself stay as they are.
        let known: Vec<&'static str> = cx
            .try_global::<configuration::Configuration>()
            .map(|c| {
                c.sections
                    .iter()
                    .flat_map(|s| s.settings.iter().map(|s| s.key))
                    .collect()
            })
            .unwrap_or_default();
        let registered = |key: &str| known.contains(&key);
        let under = p.feature.is_none().then_some(EMULATORS_SECTION);
        let order = 30 + order as i32;
        for section in pack_sections(&p.id, &p.name, &p.manifest, order, under, &registered) {
            configuration::register(cx, section);
        }
    }
}
pub fn activate(cx: &mut App) {
    contributions::register_file_editor(cx, |path, cx| pack_editor(cx, path, false));
    contributions::register_folder_editor(cx, |path, cx| pack_editor(cx, path, true));
    crate::platform::menus::register(
        cx,
        crate::platform::menus::MenuEntry::new("view", "5_more", 1., "packs.show")
            .title("Packs")
            .in_submenu(crate::contrib::console::EMULATOR_MENU),
    );

    let list = installed();
    if let Some(problem) = super::shipped_packs::problem() {
        crate::platform::output::log(cx, format!("[error] {problem}"));
    }
    register_pack_settings(cx, &list);
    configuration::register(
        cx,
        Section {
            id: EMULATORS_SECTION,
            title: "Emulators",
            order: 14,
            settings: Vec::new(),
            parent: None,
        },
    );
    // The packs' own settings are the emulators' general ones.
    configuration::register(
        cx,
        Section {
            id: "console",
            title: "General Settings",
            order: 0,
            parent: Some(EMULATORS_SECTION),
            settings: vec![
                Setting::new(DISABLED, Kind::Json, json!([]), "Packs turned off, by id: their consoles, emulators and launch configurations, or the feature they add, are left out.")
.example(r#"["n64", "saturn"]"#).order(10),
                Setting::new(EMULATOR_PATHS, Kind::Json, json!({}), "Where each emulator is, by its id in its console pack, for emulators without a setting of their own: {\"ndsemulator\": \"F:\\\\nds\\\\nds.exe\"}.")
.example(r#"{"ndsemulator": "C:\\Emulators\\NdsEmulator\\nds.exe"}"#).order(11),
                Setting::new(CHECK_RELEASES, Kind::Boolean, json!(true), "Asks GitHub, when Consoles shows and at most once an hour, for the newest releases of the emulators and the extensions' programs. Off: only Refresh in Consoles asks.").order(12),
            ],
        },
    );
    contributions::register_view_container(
        cx,
        ViewContainer {
            id: "consoles",
            title: "Consoles",
            icon: icons::GAME,
            location: Location::Sidebar,
            order: 4,
        },
    );
    contributions::register_view(
        cx,
        View::new("packs.list", "consoles", "Packs", render_list)
            .action(
                "packs.installFromFolder",
                icons::ADD,
                "Install from Folder…",
            )
            .action("packs.refresh", icons::REFRESH, "Refresh"),
    );
    contributions::register_editor_type(cx, DETAILS, |input, _, cx| {
        let id = input.resource.trim_start_matches("pack:").to_owned();
        EditorInstance::new(cx.new(|cx| PackDetails {
            focus: cx.focus_handle(),
            id,
        }))
    });
    commands::register(
        cx,
        Command::new("packs.refresh", "Refresh Packs", |_, cx| {
            reload(cx);
            check_releases(true, cx);
        })
        .category("Consoles"),
    );
    commands::register(
        cx,
        Command::new("packs.show", "Show Packs", |window, cx| {
            commands::execute("workbench.view.consoles", window, cx)
        })
        .category("Consoles"),
    );
    commands::register(
        cx,
        Command::with_arg("packs.uninstall", "Uninstall Pack…", |arg, window, cx| {
            if let Some(id) = arg {
                match uninstall(&id, cx) {
                    Ok(()) => {
                        crate::platform::output::log(cx, format!("Uninstalled the {id} pack."))
                    }
                    Err(e) => {
                        crate::platform::output::log(cx, format!("[error] Uninstalling {id}: {e}"))
                    }
                }
                return;
            }
            // Only packs installed into Studio's folder can go; the repository's stay.
            let user = packs_dir();
            let items: Vec<crate::workbench::quick_input::QuickPickItem> = installed()
                .iter()
                .filter(|p| p.dir.starts_with(&user))
                .map(|p| crate::workbench::quick_input::QuickPickItem {
                    label: format!("{}  {}", p.name, p.version).into(),
                    keys: None,
                    keywords: vec![p.id.clone().into()],
                    run: commands::RunCommand::with_arg("packs.uninstall", p.id.clone()),
                })
                .collect();
            if items.is_empty() {
                crate::platform::output::log(
                    cx,
                    "No installed pack to uninstall: the repository's packs stay.",
                );
                return;
            }
            crate::workbench::quick_input::show("Uninstall which pack?", items, window, cx);
        })
        .category("Consoles"),
    );
    commands::register(
        cx,
        Command::new(
            "packs.installFromFolder",
            "Install Pack from Folder…",
            |_, cx| {
                let picked = crate::platform::dialogs::prompt_for_paths(
                    cx,
                    gpui_kit::PathPromptOptions {
                        files: false,
                        directories: true,
                        multiple: false,
                        prompt: Some("Install Pack".into()),
                    },
                );
                cx.spawn(async move |cx| {
                    if let Ok(Ok(Some(paths))) = picked.await
                        && let Some(folder) = paths.into_iter().next()
                    {
                        cx.update(|cx| {
                            let line = match install_from(&folder, cx) {
                                Ok(t) => t,
                                Err(e) => format!("[error] Install from Folder: {e}"),
                            };
                            crate::platform::output::log(cx, line);
                        });
                    }
                })
                .detach();
            },
        )
        .category("Console Packs"),
    );
    commands::register(
        cx,
        Command::new("workbench.view.consoles", "Show Consoles", |_, cx| {
            crate::workbench::update(cx, |wb, cx| wb.show_sidebar_container("consoles", cx));
        })
        .category("View"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_is_replaced_only_by_a_complete_copy() {
        let dir = std::env::temp_dir().join(format!("cds-packs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (from, packs) = (dir.join("from"), dir.join("packs"));
        let target = packs.join("ps2");
        let put = |folder: &Path, text: &str| {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join("console.json"), text).unwrap();
        };
        let installed = || std::fs::read_to_string(target.join("console.json")).unwrap();
        let entries = || std::fs::read_dir(&packs).unwrap().count();
        put(&target, "old");
        std::fs::write(target.join("gone.txt"), "").unwrap();
        // The installed pack itself.
        replace_dir(&target, &target).unwrap();
        assert_eq!((installed().as_str(), entries()), ("old", 1));
        // A copy that fails leaves the old one.
        assert!(replace_dir(&dir.join("missing"), &target).is_err());
        assert!(replace_dir(&dir, &target).is_err());
        assert_eq!((installed().as_str(), entries()), ("old", 1));
        put(&from, "new");
        replace_dir(&from, &target).unwrap();
        assert_eq!((installed().as_str(), entries()), ("new", 1));
        assert!(!target.join("gone.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_emulator_of_every_pack_can_be_started() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../packs");
        let mut names = Vec::new();
        for dir in std::fs::read_dir(root).unwrap().flatten() {
            let Ok(text) = std::fs::read_to_string(dir.path().join("console.json")) else {
                continue;
            };
            let p = parse(serde_json::from_str(&text).unwrap(), dir.path());
            for e in &p.emulators {
                // PX86 shows its picture in Studio, not in a window of its own; without one it starts only the
                // game --game names.
                assert!(
                    e.id != "px86"
                        || e.args
                            .starts_with(&["-noui", "--game", "${game}"].map(str::to_owned)),
                    "{}: {:?}",
                    p.id,
                    e.args
                );
                let name = configuration_name(&p, e);
                names.push(name.unwrap_or_else(|| panic!("{}: nothing starts {}", p.id, e.id)));
                let Some(made) = made_configuration(&p, e) else {
                    continue;
                };
                // Only the game is asked for, and nothing of a workspace's is left unfilled.
                let args = made["args"].to_string();
                assert_eq!(args.matches("${pickFile:").count(), 1, "{args}");
                for left in ["${game}", "${firmware:", "${bios}", "${nvram}"] {
                    assert!(!args.contains(left), "{}: {args}", p.id);
                }
            }
        }
        let all = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all, "two emulators share a name: {names:?}");
        assert!(names.contains(&"PX86: PlayStation 2 game".to_owned()));
        assert!(names.contains(&"Ps2Emulator: BIOS and game disc".to_owned()));
    }

    #[test]
    fn a_made_configuration_picks_the_game_and_takes_firmware_from_settings() {
        let p = parse(
            json!({
                "id": "x", "name": "X",
                "console": { "id": "x", "name": "Console X", "games": ["iso", "bin"], "firmware": [
                    { "name": "bios", "setting": "x.bios" }, { "name": "pif" }
                ] },
                "emulators": [
                    { "id": "one", "name": "One", "programs": ["one.exe"],
                      "args": ["${game}", "--bios", "${bios}", "--pif", "${firmware:pif}", "${portFile}"] },
                    { "id": "two", "name": "Two", "pathSetting": "two.path", "args": ["${game}"] },
                    { "id": "none", "name": "None" }
                ],
                "contributes": { "launchConfigurations": [
                    { "name": "Two: a disc", "program": "${config:two.path}", "args": [] }
                ] }
            }),
            PathBuf::new(),
        );
        let made: Vec<Option<Value>> = p
            .emulators
            .iter()
            .map(|e| made_configuration(&p, e))
            .collect();
        assert_eq!(
            made[0],
            Some(json!({
                "name": "One: Console X game",
                "program": "${emulator:one}",
                "args": ["${pickFile:Choose a Console X game (.iso, .bin)}", "--bios", "${config:x.bios}",
                    "--pif", "", "${portFile}"],
            }))
        );
        assert_eq!((&made[1], &made[2]), (&None, &None));
        assert_eq!(
            configuration_name(&p, &p.emulators[1]).as_deref(),
            Some("Two: a disc")
        );
    }

    #[test]
    fn the_ps2_packs_bring_their_settings() {
        let read = |text: &str| -> Value { serde_json::from_str(text).unwrap() };
        let manifest = read(include_str!("../../../packs/ps2/console.json"));
        let online = read(include_str!("../../../packs/ps2-online/extension.json"));
        let emulators = Some(EMULATORS_SECTION);
        let mut sections =
            pack_sections("ps2", "PlayStation 2", &manifest, 30, emulators, &|_| false);
        sections.extend(pack_sections(
            "ps2-online",
            "PS2 Online",
            &online,
            31,
            None,
            &|_| false,
        ));
        let shape: Vec<(&str, &str, Option<&str>)> =
            sections.iter().map(|s| (s.id, s.title, s.parent)).collect();
        assert_eq!(
            shape,
            [
                ("pack.ps2", "PlayStation 2", Some(EMULATORS_SECTION)),
                ("pack.ps2-online", "PS2 Online", None),
            ]
        );
        let find = |key: &str| {
            sections
                .iter()
                .flat_map(|s| &s.settings)
                .find(|s| s.key == key)
                .unwrap_or_else(|| panic!("{key}"))
                .clone()
        };
        assert_eq!(sections[0].settings.len(), 12);
        assert_eq!(sections[1].settings.len(), 31);
        assert!(find("ps2Emulator.path").common);
        assert!(matches!(find("ps2Emulator.renderer").kind, Kind::Enum(ref v) if v.len() == 3));
        assert_eq!(
            find("ps2Online.debugApiPort").kind,
            Kind::Number {
                min: Some(1.),
                max: Some(65535.),
                integer: true
            }
        );
        // The retail rooms and games are the defaults, from the pack.
        assert_eq!(
            find("ps2Online.briefingRooms")
                .default
                .as_array()
                .map(Vec::len),
            Some(11)
        );
        assert_eq!(
            find("ps2Online.defaultGames")
                .default
                .as_array()
                .map(Vec::len),
            Some(27)
        );
        // Keys already registered are left to their owner.
        let without = pack_sections(
            "ps2",
            "PlayStation 2",
            &manifest,
            30,
            Some(EMULATORS_SECTION),
            &|k| k == "ps2Emulator.path",
        );
        assert_eq!(without[0].settings.len(), 11);
    }

    #[test]
    fn every_emulator_says_where_its_releases_are() {
        for p in installed().iter().filter(|p| p.feature.is_none()) {
            assert!(p.emulators.iter().any(|e| e.id == "px86"), "{}", p.id);
            for e in &p.emulators {
                assert!(e.release.is_some(), "{}: {}", p.id, e.id);
            }
        }
        // A console with an emulator in Rust offers it and PX86.
        for (console, id) in [
            ("ps2", "ps2emulator"),
            ("nds", "ndsemulator"),
            ("xbox", "xboxemulator"),
        ] {
            assert_eq!(for_console(console).unwrap().emulators[0].id, id);
        }
    }

    #[test]
    fn reads_the_repository_packs() {
        let list = installed();
        assert!(list.len() >= 11);
        for p in &list {
            assert!(p.problems.is_empty(), "{}: {:?}", p.id, p.problems);
        }
        let ps2 = for_console("ps2").expect("the PS2 pack");
        assert_eq!(
            ps2.emulators[0].path_setting.as_deref(),
            Some("ps2Emulator.path")
        );
        assert!(read_file(&ps2, "console.json").is_some());
        assert!(read_file(&ps2, "../ps2/console.json").is_none());
    }

    #[gpui_kit::test]
    fn an_extension_pack_turns_its_feature_on(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            let pack = installed()
                .into_iter()
                .find(|p| p.id == "map-editor")
                .expect("the Map Editor pack");
            // No console's list has it.
            assert!(active(cx).iter().all(|p| p.id != "map-editor"));
            assert!(!is_feature_on(cx, "map-editor"));
            assert!(missing_feature(cx, &pack).is_some());
            register_feature(cx, "map-editor");
            assert!(is_feature_on(cx, "map-editor"));
            assert!(missing_feature(cx, &pack).is_none());
            let sections = pack_sections(&pack.id, &pack.name, &pack.manifest, 0, None, &|_| false);
            assert_eq!((sections.len(), sections[0].parent), (1, None));
        });
    }

    #[gpui_kit::test]
    fn opens_files_in_the_editors_packs_name(cx: &mut gpui_kit::TestAppContext) {
        assert!(glob_matches("*.ps2", "Mcd001.PS2"));
        assert!(!glob_matches("*.ps2", "Mcd001.ps2.txt"));
        assert!(glob_matches("*hdd*.raw", "DEV9hdd.raw") && glob_matches("?.a", "x.a"));
        assert!(!glob_matches("*hdd*.raw", "disk.raw") && !glob_matches("?.a", ".a"));
        cx.update(|cx| {
            let open = |cx: &App, name: &str, folder| pack_editor(cx, Path::new(name), folder);
            // An editor Studio does not have: the file opens as any other.
            assert!(open(cx, "Card.ps2", false).is_none());
            for id in ["ps2.memoryCard", "ps2.hdd"] {
                contributions::register_named_editor(cx, id, move |path| EditorInput {
                    type_id: id,
                    resource: path.display().to_string().into(),
                    title: "".into(),
                    icon: icons::FILE,
                    description: None,
                });
            }
            let id = |name: &str, folder| open(cx, name, folder).map(|i| i.type_id);
            assert_eq!(id("Card.ps2", false), Some("ps2.memoryCard"));
            assert_eq!(id("Card.ps2", true), Some("ps2.memoryCard"));
            assert_eq!(id("my HDD 1.raw", false), Some("ps2.hdd"));
            assert_eq!(id("my HDD 1.raw", true), None);
            assert_eq!(id("notes.txt", false), None);
        });
    }

    #[test]
    fn says_what_is_wrong_with_a_manifest() {
        assert_eq!(problems(&json!("x")).len(), 1);
        let p = problems(&json!({"id": "Bad Id", "name": "", "version": "1", "console": {}}));
        assert_eq!(p.len(), 5);
        assert!(problems(&json!({"id": "x", "name": "X", "version": "1.2.3", "console": {"id": "x", "name": "X"}})).is_empty());
        let extension =
            |feature| json!({"id": "x", "name": "X", "version": "1.2.3", "feature": feature});
        assert!(problems(&extension(json!("map-editor"))).is_empty());
        assert_eq!(problems(&extension(json!("Map Editor"))).len(), 1);
        let nothing = manifest_json(
            "extension.json",
            r#"{"id":"x","name":"X","version":"1.2.3"}"#,
        );
        assert_eq!(problems(&nothing.unwrap()).len(), 1);
    }
}
