//! Console workspaces (`web/src/contrib/console/consoleWorkspace.ts` and `workspaceCommands.ts`): one file per game
//! project, typed by console (.cdps2, .cdn64, .cdsnes...), holding how to run it (the emulator and its arguments,
//! the game, BIOS / firmware), its media (memory cards and other storage by slot), its controller bindings and the
//! editors to open. Paths are kept relative to the file when they are inside its folder, so a project folder can
//! move or be shared. The workspace opened last is the one F5 starts.

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use gpui_kit::{App, Global, PathPromptOptions, PromptLevel, Window};
use serde_json::{Map, Value, json};

use super::{
    cdp::pb,
    launch::{self, LaunchConfig},
    target::{self, State},
};
use crate::{
    base::storage,
    contrib::packs::{self, Pack},
    platform::{commands, dialogs, output},
    workbench::{self, quick_input},
};

pub const WORKSPACE_VERSION: u64 = 1;

/// The editors a workspace can open after starting: its id in the file, the name, the command and the editor type.
pub const LAYOUT_EDITORS: [(&str, &str, &str, &str); 4] = [
    ("game", "Game", "console.openGame", super::game::GAME_VIEW),
    (
        "disassembly",
        "Disassembly",
        "console.openDisassembly",
        super::disassembly::DISASSEMBLY,
    ),
    (
        "memory",
        "Memory",
        "console.openMemory",
        super::memory::MEMORY,
    ),
    (
        "setup",
        "Console Setup",
        "console.setup",
        super::setup::SETUP,
    ),
];

/// A console's workspace file extension: .cd<console id>.
pub fn extension(console: &str) -> String {
    format!(".cd{console}")
}

/// The console a workspace file is for, from its extension; None for other files. A .cds script shares the .cd
/// prefix but is source, not a workspace for a console "s".
pub fn workspace_console(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let id = ext.strip_prefix("cd")?;
    (!id.is_empty() && id != "s" && id.chars().all(|c| c.is_ascii_alphanumeric()))
        .then(|| id.to_owned())
}

/// A workspace file, kept as its JSON so keys Studio does not know survive a save.
#[derive(Clone, Debug, PartialEq)]
pub struct Workspace(pub Value);

impl Workspace {
    fn text(&self, key: &str) -> String {
        self.0[key].as_str().unwrap_or_default().to_owned()
    }
    pub fn console(&self) -> String {
        self.text("console")
    }
    pub fn name(&self) -> String {
        Some(self.text("name"))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Console workspace".into())
    }
    pub fn emulator_id(&self) -> Option<String> {
        self.0["emulator"]["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }
    pub fn program(&self) -> String {
        self.0["emulator"]["program"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }
    pub fn args(&self) -> Vec<String> {
        strings(&self.0["emulator"]["args"])
    }
    pub fn cwd(&self) -> Option<String> {
        self.0["emulator"]["cwd"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }
    pub fn game(&self) -> Option<String> {
        self.0["game"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    }
    /// A string table (`firmware`, `storage`) in key order.
    pub fn table(&self, key: &str) -> Vec<(String, String)> {
        self.0[key]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect()
    }
    pub fn controllers(&self) -> Map<String, Value> {
        self.0["controllers"]
            .as_object()
            .cloned()
            .unwrap_or_default()
    }
    pub fn layout(&self) -> Vec<String> {
        match self.0["layout"]["editors"].as_array() {
            Some(_) => strings(&self.0["layout"]["editors"]),
            None => vec!["game".into()],
        }
    }

    pub fn set(&mut self, key: &str, value: Value) {
        if !self.0.is_object() {
            self.0 = json!({});
        }
        if value.is_null() {
            if let Some(o) = self.0.as_object_mut() {
                o.remove(key);
            }
        } else {
            self.0[key] = value;
        }
    }
    pub fn set_emulator(&mut self, key: &str, value: Value) {
        if !self.0["emulator"].is_object() {
            self.0["emulator"] = json!({});
        }
        self.0["emulator"][key] = value;
    }
    /// Sets (or, with None, removes) an entry of a string table (`firmware`, `storage`).
    pub fn set_entry(&mut self, table: &str, key: &str, value: Option<String>) {
        if !self.0[table].is_object() {
            self.0[table] = json!({});
        }
        let t = self.0[table].as_object_mut().expect("an object");
        match value {
            Some(v) => {
                t.insert(key.to_owned(), json!(v));
            }
            None => {
                t.remove(key);
            }
        }
    }
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| s.as_str().map(str::to_owned))
        .collect()
}

/// What is wrong with a parsed workspace (nothing for a usable one).
pub fn validate(value: &Value) -> Vec<String> {
    let Some(w) = value.as_object() else {
        return vec!["The file is not a JSON object.".into()];
    };
    let mut problems = Vec::new();
    if w.get("console")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty)
    {
        problems.push("\"console\" names the console (like \"ps2\").".into());
    }
    match w.get("emulator").and_then(Value::as_object) {
        None => problems.push("\"emulator\" says how to start it: {\"program\", \"args\"}.".into()),
        Some(e) => {
            if !e.get("program").is_some_and(Value::is_string) {
                problems.push(
                    "\"emulator.program\" is the emulator's path (or a ${config:…} setting)."
                        .into(),
                );
            }
            if !e
                .get("args")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().all(Value::is_string))
            {
                problems.push("\"emulator.args\" is a list of strings.".into());
            }
        }
    }
    for key in ["firmware", "storage", "controllers"] {
        if w.get(key).is_some_and(|v| !v.is_object()) {
            problems.push(format!("\"{key}\" is an object."));
        }
    }
    problems
}

pub fn parse(text: &str) -> Result<Workspace, Vec<String>> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| vec![format!("Not valid JSON: {e}")])?;
    let problems = validate(&value);
    if !problems.is_empty() {
        return Err(problems);
    }
    let mut w = Workspace(value);
    if w.0.get("version").is_none() {
        w.0["version"] = json!(WORKSPACE_VERSION);
    }
    Ok(w)
}

pub fn serialize(w: &Workspace) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(&w.0).unwrap_or_default()
    )
}

/// A path as the workspace keeps it: relative to the workspace's folder when inside it.
pub fn to_workspace_path(file: &Path, path: &str) -> String {
    let Some(dir) = file.parent() else {
        return path.to_owned();
    };
    let lower = |p: &Path| p.to_string_lossy().to_lowercase().replace('/', "\\");
    let (d, p) = (lower(dir), lower(Path::new(path)));
    let prefix = format!("{}\\", d.trim_end_matches('\\'));
    if p.starts_with(&prefix) {
        path[prefix.len()..].to_owned()
    } else {
        path.to_owned()
    }
}

/// A path from the workspace as an absolute path (placeholders and absolute paths as they are).
pub fn from_workspace_path(file: &Path, path: &str) -> String {
    let absolute = path.starts_with('\\')
        || path.starts_with('/')
        || path.starts_with("${")
        || (path.len() > 2 && path.as_bytes()[1] == b':');
    if path.is_empty() || absolute {
        return path.to_owned();
    }
    let dir = file.parent().unwrap_or(Path::new(""));
    path.split(['\\', '/'])
        .fold(dir.to_path_buf(), |p, part| p.join(part))
        .display()
        .to_string()
}

fn folder_of(file: &Path) -> String {
    file.parent()
        .map(|d| d.display().to_string())
        .unwrap_or_default()
}

/// The launch configuration a workspace starts with: its own placeholders filled, the rest left to the launch. A
/// firmware file the workspace does not name comes from the console's setting for it, when it has one, so files
/// set up once in Settings reach every workspace.
pub fn workspace_launch(file: &Path, w: &Workspace, pack: Option<&Pack>) -> LaunchConfig {
    let mut firmware: Vec<(String, String)> = w
        .table("firmware")
        .into_iter()
        .map(|(k, v)| (k, from_workspace_path(file, &v)))
        .collect();
    for f in pack.map(|p| p.firmware.as_slice()).unwrap_or_default() {
        if !firmware.iter().any(|(k, v)| *k == f.name && !v.is_empty())
            && let Some(setting) = &f.setting
        {
            firmware.push((f.name.clone(), format!("${{config:{setting}}}")));
        }
    }
    let game = w
        .game()
        .map(|g| from_workspace_path(file, &g))
        .unwrap_or_default();
    let dir = folder_of(file);
    let fill = |text: &str| -> String {
        let mut out = text.replace("${game}", &game);
        for (name, path) in &firmware {
            out = out.replace(&format!("${{firmware:{name}}}"), path);
            if name == "bios" || name == "nvram" {
                out = out.replace(&format!("${{{name}}}"), path);
            }
        }
        // Firmware the workspace does not have.
        while let Some(start) = out.find("${firmware:") {
            let Some(len) = out[start..].find('}') else {
                break;
            };
            out.replace_range(start..start + len + 1, "");
        }
        out = out.replace("${bios}", "").replace("${nvram}", "");
        out.replace("${workspaceDir}", &dir)
    };
    LaunchConfig {
        name: w.name(),
        program: fill(&w.program()),
        args: w.args().iter().map(|a| fill(a)).collect(),
        cwd: Some(
            w.cwd()
                .map(|c| fill(&from_workspace_path(file, &c)))
                .unwrap_or(dir),
        ),
    }
}

/// How a workspace starts an emulator its console's pack names.
pub fn workspace_emulator(e: &packs::Emulator) -> Value {
    json!({ "id": e.id, "program": format!("${{emulator:{}}}", e.id), "args": e.args })
}

/// A new workspace for a console, as New Console Workspace writes it.
pub fn new_workspace(pack: &Pack, name: &str, emulator: Option<&packs::Emulator>) -> Workspace {
    Workspace(json!({
        "version": WORKSPACE_VERSION,
        "console": pack.console_id,
        "name": name,
        "emulator": emulator.map(workspace_emulator).unwrap_or_else(|| json!({ "program": "", "args": ["${game}"] })),
        "firmware": {},
        "storage": {},
        "controllers": {},
        "layout": { "editors": ["game"] },
    }))
}

/// The workspace's title: its file name without the extension.
pub fn title(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// ── The open workspace ───────────────────────────────────────────────────────

const REMEMBERED: &str = "consoleWorkspace";

#[derive(Default)]
struct Active(Option<(PathBuf, Workspace)>);
impl Global for Active {}

/// The console workspace opened last (its file and contents), which F5 starts.
pub fn active(cx: &App) -> Option<(PathBuf, Workspace)> {
    cx.try_global::<Active>().and_then(|a| a.0.clone())
}

pub fn set_active(path: &Path, w: Workspace, cx: &mut App) {
    cx.set_global(Active(Some((path.to_owned(), w))));
    storage::set(REMEMBERED, json!({ "path": path.display().to_string() }));
    cx.refresh_windows();
}

pub fn read(path: &Path) -> Result<Workspace, Vec<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(e) => Err(vec![e.to_string()]),
    }
}

pub fn write(path: &Path, w: &Workspace, cx: &mut App) -> Result<(), String> {
    crate::base::safe_file::write_quick(path, serialize(w).as_bytes())
        .map_err(|e| e.to_string())?;
    if active(cx).is_some_and(|(p, _)| p == path) {
        cx.set_global(Active(Some((path.to_owned(), w.clone()))));
        cx.refresh_windows();
    }
    Ok(())
}

/// Reopens the workspace that was active when Studio closed.
pub fn restore(cx: &mut App) {
    let Some(path) = storage::get(REMEMBERED).and_then(|v| v["path"].as_str().map(PathBuf::from))
    else {
        return;
    };
    if let Ok(w) = read(&path) {
        cx.set_global(Active(Some((path, w))));
    }
}

/// The open workspace's bindings for `system`, which take the place of the settings' (None: not this console's).
pub fn controllers_for(cx: &App, system: &str) -> Option<Map<String, Value>> {
    let (_, w) = active(cx)?;
    (w.console() == system).then(|| w.controllers())
}

/// Saves a port's bindings into the open workspace when it is `system`'s; false when it is not.
pub fn save_controllers(cx: &mut App, system: &str, port: &str, bindings: Option<Value>) -> bool {
    let Some((path, mut w)) = active(cx).filter(|(_, w)| w.console() == system) else {
        return false;
    };
    let mut controllers = w.controllers();
    match bindings {
        Some(b) => {
            controllers.insert(port.to_owned(), b);
        }
        None => {
            controllers.remove(port);
        }
    }
    w.set("controllers", Value::Object(controllers));
    if let Err(e) = write(&path, &w, cx) {
        output::log(cx, format!("[error] Saving {}: {e}", path.display()));
    }
    true
}

// ── Commands ─────────────────────────────────────────────────────────────────

fn say(cx: &mut App, line: impl Into<String>) {
    output::log(cx, line.into());
}

fn pick_path(
    cx: &mut App,
    prompt: String,
    folders: bool,
    then: impl FnOnce(Option<PathBuf>, &mut App) + 'static,
) {
    let answer = dialogs::prompt_for_paths(
        cx,
        PathPromptOptions {
            files: !folders,
            directories: folders,
            multiple: false,
            prompt: Some(prompt.into()),
        },
    );
    cx.spawn(async move |cx| {
        let path = match answer.await {
            Ok(Ok(Some(paths))) => paths.into_iter().next(),
            _ => None,
        };
        cx.update(|cx| then(path, cx));
    })
    .detach();
}

/// Open Console Workspace…: a workspace file, opened in its editor (which makes it the active one).
pub fn open_dialog(window: &mut Window, cx: &mut App) {
    let window_handle = window.window_handle();
    pick_path(
        cx,
        "Open Console Workspace (.cdps2, .cdnds…)".into(),
        false,
        move |path, cx| {
            let Some(path) = path else { return };
            if workspace_console(&path).is_none() {
                say(
                    cx,
                    format!(
                        "[warning] {} is not a console workspace (.cd<console>).",
                        path.display()
                    ),
                );
                return;
            }
            let _ = window_handle.update(cx, |_, window, cx| open(&path, window, cx));
        },
    );
}

/// Opens a workspace file in the workspace editor.
pub fn open(path: &Path, window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(super::workspace_editor::input(path), true, window, cx);
}

/// New Console Workspace…: a console, a name, the emulator, the game and firmware; written beside the project and
/// opened.
pub fn create(window: &mut Window, cx: &mut App) {
    let consoles: Vec<_> = packs::active(cx)
        .into_iter()
        .filter(|p| !p.console_id.is_empty())
        .collect();
    if consoles.is_empty() {
        say(
            cx,
            "[warning] No console packs are enabled: turn one on in the Consoles view.",
        );
        return;
    }
    if consoles.len() == 1 {
        create_for(consoles[0].id.clone(), window, cx);
        return;
    }
    let connected = target::description(cx)
        .and_then(|d| d.system.as_ref())
        .map(|s| s.id.clone());
    let mut consoles = consoles;
    consoles.sort_by_key(|p| Some(&p.console_id) != connected.as_ref());
    let items = consoles
        .iter()
        .map(|p| quick_input::QuickPickItem {
            label: format!("{}  {}", p.console_name, extension(&p.console_id)).into(),
            keys: None,
            keywords: vec![p.console_id.clone().into()],
            run: commands::RunCommand::with_arg("console.newWorkspaceFor", p.id.clone()),
        })
        .collect();
    quick_input::show("Which console is this workspace for?", items, window, cx);
}

/// New Console Workspace for one pack's console (`console.newWorkspaceFor <pack id>`).
pub fn create_for(pack_id: String, window: &mut Window, cx: &mut App) {
    let Some(pack) = packs::active(cx).into_iter().find(|p| p.id == pack_id) else {
        return;
    };
    let console_name = pack.console_name.clone();
    quick_input::prompt(
        format!("Name the {console_name} workspace (Enter to go on)"),
        move |name, window, cx| {
            let name = name.trim().to_owned();
            if name.is_empty() {
                return;
            }
            let pack = pack.clone();
            let folder = crate::contrib::files::folder(cx);
            let window_handle = window.window_handle();
            let go = move |folder: PathBuf, cx: &mut App| {
                let file: String = name
                    .chars()
                    .map(|c| if "<>:\"/\\|?*".contains(c) { '-' } else { c })
                    .collect();
                let path = folder.join(format!("{file}{}", extension(&pack.console_id)));
                let _ = window_handle.update(cx, |_, window, cx| {
                    if path.exists() {
                        let answer = window.prompt(
                            PromptLevel::Warning,
                            &format!("{} already exists. Replace it?", path.display()),
                            None,
                            &["Replace", "Cancel"],
                            cx,
                        );
                        let (pack, name, path) = (pack.clone(), name.clone(), path.clone());
                        cx.spawn(async move |cx| {
                            if answer.await == Ok(0) {
                                cx.update(|cx| pick_emulator(pack, name, path, cx));
                            }
                        })
                        .detach();
                    } else {
                        pick_emulator(pack.clone(), name.clone(), path.clone(), cx);
                    }
                });
            };
            match folder {
                Some(f) => go(f, cx),
                None => pick_path(
                    cx,
                    "Where should the workspace be kept?".into(),
                    true,
                    move |f, cx| {
                        if let Some(f) = f {
                            go(f, cx)
                        }
                    },
                ),
            }
        },
        window,
        cx,
    );
}

/// The emulator a new workspace uses: the first one set up on this machine, else the first.
fn pick_emulator(pack: std::sync::Arc<Pack>, name: String, path: PathBuf, cx: &mut App) {
    let emulator = pack
        .emulators
        .iter()
        .find(|e| !packs::effective_path(cx, e).trim().is_empty())
        .or(pack.emulators.first())
        .cloned();
    let mut w = new_workspace(&pack, &name, emulator.as_ref());
    let games = pack.games.join(", ");
    let prompt = if games.is_empty() {
        format!("Choose the {} game", pack.console_name)
    } else {
        format!("Choose the {} game ({games})", pack.console_name)
    };
    pick_path(cx, prompt, false, move |game, cx| {
        if let Some(game) = game {
            w.set(
                "game",
                json!(to_workspace_path(&path, &game.display().to_string())),
            );
        }
        choose_firmware(pack, w, path, 0, cx);
    });
}

/// Asks for each firmware file the console needs that Settings do not already hold, then writes the workspace.
fn choose_firmware(
    pack: std::sync::Arc<Pack>,
    mut w: Workspace,
    path: PathBuf,
    from: usize,
    cx: &mut App,
) {
    for (i, f) in pack.firmware.iter().enumerate().skip(from) {
        let known = f
            .setting
            .as_deref()
            .map(|s| crate::platform::configuration::get_string(cx, s).to_string())
            .unwrap_or_default();
        if !known.trim().is_empty() {
            w.set_entry("firmware", &f.name, Some(to_workspace_path(&path, &known)));
            continue;
        }
        let (name, optional) = (f.name.clone(), f.optional);
        let title = Some(f.title.clone())
            .filter(|t| !t.is_empty())
            .unwrap_or(format!("Choose the {name}"));
        pick_path(cx, title, false, move |file, cx| {
            match file {
                Some(file) => w.set_entry(
                    "firmware",
                    &name,
                    Some(to_workspace_path(&path, &file.display().to_string())),
                ),
                None if !optional => say(
                    cx,
                    format!("[warning] No {name} chosen: set it in the workspace before starting."),
                ),
                None => {}
            }
            choose_firmware(pack, w, path, i + 1, cx);
        });
        return;
    }
    if let Err(e) = write(&path, &w, cx) {
        say(cx, format!("[error] Writing {}: {e}", path.display()));
        return;
    }
    set_active(&path, w, cx);
    say(
        cx,
        format!("Created {}. Start (F5) runs it.", path.display()),
    );
    if let Some(window) = cx.active_window() {
        let _ = window.update(cx, |_, window, cx| open(&path, window, cx));
    }
}

/// Starts a workspace: launches its emulator, then inserts its media and opens its editors once it is connected.
pub fn start(path: &Path, window: &mut Window, cx: &mut App) {
    let w = match read(path) {
        Ok(w) => w,
        Err(problems) => {
            say(
                cx,
                format!("[error] {}: {}", path.display(), problems.join(" ")),
            );
            return;
        }
    };
    set_active(path, w.clone(), cx);
    let pack = packs::active(cx)
        .into_iter()
        .find(|p| p.console_id == w.console());
    let Some(pack) = pack else {
        say(
            cx,
            format!(
                "[error] No enabled pack is for \"{}\". Enable or install its pack in the Consoles view, then start again.",
                w.console()
            ),
        );
        return;
    };
    let mut config = workspace_launch(path, &w, Some(&pack));
    for e in &pack.emulators {
        let at = packs::effective_path(cx, e);
        config.program = config
            .program
            .replace(&format!("${{emulator:{}}}", e.id), &at);
    }
    if config.program.trim().is_empty() || config.program.contains("${emulator:") {
        let name = w
            .emulator_id()
            .and_then(|id| pack.emulators.iter().find(|e| e.id == id))
            .map(|e| e.name.clone())
            .unwrap_or_else(|| "The emulator".into());
        say(
            cx,
            format!(
                "[error] {name} is not set up on this machine: set its path in the Consoles view."
            ),
        );
        return;
    }
    launch::start_workspace(config, path, window, cx);
    let path = path.to_owned();
    cx.spawn(async move |cx| {
        // Wait for the connection and the description (its storage slots), up to a minute.
        for _ in 0..240 {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            let ready = cx.update(|cx| match target::console(cx) {
                Some(c) if c.state == State::Connected && c.description.is_some() => Some(true),
                Some(c) if matches!(c.state, State::Error | State::Exited | State::Idle) => {
                    Some(false)
                }
                _ => None,
            });
            match ready {
                Some(true) => {
                    cx.update(|cx| after_start(&path, &w, cx));
                    return;
                }
                Some(false) => return,
                None => {}
            }
        }
    })
    .detach();
}

/// Inserts the workspace's media into their slots (creating cards that do not exist yet) and opens its editors.
fn after_start(path: &Path, w: &Workspace, cx: &mut App) {
    let slots: Vec<pb::StorageSlot> = target::description(cx)
        .map(|d| d.storage.clone())
        .unwrap_or_default();
    for (slot_id, stored) in w.table("storage") {
        let Some(slot) = slots.iter().find(|s| s.id == slot_id).cloned() else {
            say(
                cx,
                format!(
                    "[warning] This emulator has no storage slot {slot_id}; the workspace's {stored} was not inserted."
                ),
            );
            continue;
        };
        let file = from_workspace_path(path, &stored);
        let current = slot.current.as_ref().map(|m| m.path.to_lowercase());
        if current.as_deref() == Some(file.to_lowercase().as_str()) {
            continue;
        }
        if Path::new(&file).exists() {
            let request = pb::InsertStorageRequest {
                slot: slot_id.clone(),
                path: file.clone(),
                format: String::new(),
                read_only: false,
            };
            target::call(
                cx,
                "Insert",
                |c| async move { c.storage_client().insert(request).await },
                |_, cx| target::refresh_description(cx),
            );
        } else {
            // A file format its name ends in; else a folder (PCSX2's folder cards) when the slot takes them.
            let lower = file.to_lowercase();
            let format = slot
                .formats
                .iter()
                .find(|f| {
                    f.extensions
                        .iter()
                        .any(|e| lower.ends_with(&e.to_lowercase()))
                })
                .or_else(|| slot.formats.iter().find(|f| f.extensions.is_empty()))
                .or(slot.formats.first());
            let request = pb::CreateStorageRequest {
                slot: slot_id.clone(),
                format: format.map(|f| f.id.clone()).unwrap_or_default(),
                size: format.and_then(|f| f.sizes.first().copied()).unwrap_or(0),
                path: file.clone(),
                insert: true,
            };
            let name = slot.name.clone();
            target::call(
                cx,
                "Create",
                |c| async move { c.storage_client().create(request).await },
                move |_, cx| {
                    output::log(cx, format!("Created {stored} for {name}."));
                    target::refresh_description(cx)
                },
            );
        }
    }
    let layout = w.layout();
    if let Some(window) = cx.active_window() {
        let _ = window.update(cx, |_, window, cx| {
            for (id, _, command, _) in LAYOUT_EDITORS {
                if layout.iter().any(|l| l == id) {
                    commands::execute(command, window, cx);
                }
            }
        });
    }
}

/// Save Current Setup: the media in the slots and the open console editors, into the active workspace.
pub fn save_setup(cx: &mut App) {
    let Some((path, mut w)) = active(cx) else {
        say(cx, "Open a console workspace first.");
        return;
    };
    let Some(d) = target::description(cx).cloned() else {
        say(cx, "Start the console workspace first.");
        return;
    };
    let system = d.system.as_ref().map(|s| s.id.clone()).unwrap_or_default();
    if system != w.console() {
        say(
            cx,
            format!(
                "[warning] The running console is {system}, not the workspace's ({}).",
                w.console()
            ),
        );
        return;
    }
    let mut storage = Map::new();
    for slot in &d.storage {
        if let Some(m) = slot.current.as_ref().filter(|m| !m.path.is_empty()) {
            storage.insert(slot.id.clone(), json!(to_workspace_path(&path, &m.path)));
        }
    }
    let open: Vec<String> = workbench::read(cx, |wb, _| {
        wb.all_editors()
            .map(|e| e.input.type_id.to_string())
            .collect()
    })
    .unwrap_or_default();
    let layout: Vec<&str> = LAYOUT_EDITORS
        .iter()
        .filter(|(_, _, _, type_id)| open.iter().any(|o| o == type_id))
        .map(|(id, ..)| *id)
        .collect();
    w.set("storage", Value::Object(storage));
    if !layout.is_empty() {
        w.set("layout", json!({ "editors": layout }));
    }
    match write(&path, &w, cx) {
        Ok(()) => say(cx, format!("Saved the setup into {}.", w.name())),
        Err(e) => say(cx, format!("[error] Saving {}: {e}", path.display())),
    }
}

/// Register Console Workspace File Types with Windows: .cd<console> files open in Studio (per user, no admin).
pub fn register_file_types(cx: &mut App) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let ids: Vec<String> = packs::packs(cx)
        .iter()
        .map(|p| p.console_id.clone())
        .filter(|c| !c.is_empty())
        .collect();
    match register_with_windows(&exe, &ids) {
        Ok(()) => say(
            cx,
            format!(
                "Registered {} with Windows: they open in Code Designer Studio.",
                ids.iter()
                    .map(|i| extension(i))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ),
        Err(e) => say(cx, format!("[error] Registering the file types: {e}")),
    }
}

#[cfg(windows)]
fn register_with_windows(exe: &Path, consoles: &[String]) -> Result<(), String> {
    let reg = |args: &[&str]| -> Result<(), String> {
        let out = std::process::Command::new("reg")
            .args(args)
            .output()
            .map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
        }
    };
    let class = r"HKCU\Software\Classes\CodeDesignerStudio.ConsoleWorkspace";
    let command = format!("\"{}\" \"%1\"", exe.display());
    reg(&[
        "add",
        class,
        "/ve",
        "/d",
        "Code Designer console workspace",
        "/f",
    ])?;
    reg(&[
        "add",
        &format!(r"{class}\DefaultIcon"),
        "/ve",
        "/d",
        &format!("{},0", exe.display()),
        "/f",
    ])?;
    reg(&[
        "add",
        &format!(r"{class}\shell\open\command"),
        "/ve",
        "/d",
        &command,
        "/f",
    ])?;
    for id in consoles {
        reg(&[
            "add",
            &format!(r"HKCU\Software\Classes\{}", extension(id)),
            "/ve",
            "/d",
            "CodeDesignerStudio.ConsoleWorkspace",
            "/f",
        ])?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn register_with_windows(_: &Path, _: &[String]) -> Result<(), String> {
    Err("file types are registered on Windows only".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extensions_name_their_console_but_not_cds_scripts() {
        assert_eq!(
            workspace_console(Path::new("a/SOCOM II.cdps2")).as_deref(),
            Some("ps2")
        );
        assert_eq!(
            workspace_console(Path::new("x.CDNDS")).as_deref(),
            Some("nds")
        );
        assert_eq!(workspace_console(Path::new("x.cds")), None);
        assert_eq!(workspace_console(Path::new("x.json")), None);
        assert_eq!(extension("ps2"), ".cdps2");
    }

    #[test]
    fn checks_and_reads_back_what_it_writes() {
        assert!(parse("[]").is_err());
        let problems =
            parse(r#"{"console":"ps2","emulator":{"program":1,"args":[2]},"storage":[]}"#)
                .unwrap_err();
        assert_eq!(problems.len(), 3, "{problems:?}");
        let w =
            parse(r#"{"console":"ps2","emulator":{"program":"p","args":["${game}"]},"extra":5}"#)
                .unwrap();
        assert_eq!(w.name(), "Console workspace");
        assert_eq!(w.layout(), ["game"]);
        let again = parse(&serialize(&w)).unwrap();
        assert_eq!(again.0["extra"], 5);
        assert_eq!(again.0["version"], 1);
    }

    #[test]
    fn keeps_paths_inside_the_folder_relative() {
        let file = Path::new(r"C:\Projects\Socom\Socom.cdps2");
        assert_eq!(
            to_workspace_path(file, r"C:\Projects\Socom\cards\a.ps2"),
            r"cards\a.ps2"
        );
        assert_eq!(
            to_workspace_path(file, r"F:\Games\socom.iso"),
            r"F:\Games\socom.iso"
        );
        assert_eq!(
            from_workspace_path(file, r"cards\a.ps2"),
            r"C:\Projects\Socom\cards\a.ps2"
        );
        assert_eq!(from_workspace_path(file, r"F:\x.iso"), r"F:\x.iso");
        assert_eq!(from_workspace_path(file, "${config:a}"), "${config:a}");
    }

    #[test]
    fn fills_the_game_firmware_and_folder() {
        let file = Path::new(r"C:\P\S.cdps2");
        let w = parse(
            r#"{"console":"ps2","name":"S","emulator":{"program":"${emulator:ps2emulator}","args":["bios","${bios}","--nvram","${nvram}","--disc","${game}","${firmware:rom}","${workspaceDir}"]},
               "game":"s.iso","firmware":{"bios":"b.bin"}}"#,
        )
        .unwrap();
        let pack = packs::parse(
            serde_json::json!({"id":"ps2","name":"PS2","version":"1.0.0","console":{"id":"ps2","name":"PS2",
                "firmware":[{"name":"bios"},{"name":"nvram","setting":"ps2Emulator.nvram"}]}}),
            PathBuf::new(),
        );
        let c = workspace_launch(file, &w, Some(&pack));
        assert_eq!(c.program, "${emulator:ps2emulator}");
        assert_eq!(
            c.args,
            [
                "bios",
                r"C:\P\b.bin",
                "--nvram",
                "${config:ps2Emulator.nvram}",
                "--disc",
                r"C:\P\s.iso",
                "",
                r"C:\P"
            ]
        );
        assert_eq!(c.cwd.as_deref(), Some(r"C:\P"));
    }
}
