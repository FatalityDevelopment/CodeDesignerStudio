//! Launch configurations (`consoleService.ts`'s `launchConfigurations` and `resolveConfig`): the user's
//! `console.launchConfigurations`, else the PS2 pack's, with their placeholders filled from settings and the file
//! dialog.

use std::path::{Path, PathBuf};

use gpui_kit::{App, PathPromptOptions, Window};
use serde_json::Value;

use super::target::{self, Launch};
use crate::platform::configuration;

#[derive(Clone, Debug, PartialEq)]
pub struct LaunchConfig {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
}

impl LaunchConfig {
    /// The files it asks for, by the titles of their dialogs.
    pub fn files(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for text in self.args.iter().chain([&self.program]) {
            for part in text.split("${pickFile:").skip(1) {
                let title = part.split('}').next().unwrap_or_default();
                if !out.iter().any(|t| t == title) {
                    out.push(title.to_owned());
                }
            }
        }
        out
    }
}

fn parse(list: &Value) -> Vec<LaunchConfig> {
    list.as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|c| {
                    Some(LaunchConfig {
                        name: c.get("name")?.as_str()?.to_owned(),
                        program: c.get("program")?.as_str()?.to_owned(),
                        args: c
                            .get("args")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(|v| v.as_str().map(str::to_owned))
                                    .collect()
                            })
                            .unwrap_or_default(),
                        cwd: c.get("cwd").and_then(Value::as_str).map(str::to_owned),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The emulators' MCP servers (the pack's `mcp`): name, command, arguments and what it is for, for each emulator
/// whose path is set (its path setting, or Console: Emulator Paths). It attaches to the emulator Studio is connected to, else to the address its setting names.
pub fn emulator_mcp_servers(cx: &App) -> Vec<(String, String, Vec<String>, String)> {
    let connected = super::target::console(cx)
        .filter(|c| c.state == super::target::State::Connected)
        .and_then(|c| Some((c.address.clone()?, c.hello.as_ref()?.emulator_name.clone())));
    let mut out = Vec::new();
    let packs = crate::contrib::packs::active(cx);
    for e in packs.iter().flat_map(|p| {
        p.manifest["emulators"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    }) {
        let e = &e;
        let (Some(id), Some(mcp)) = (e["id"].as_str(), e.get("mcp")) else {
            continue;
        };
        // Its own path setting (the PS2's), else its entry in Console: Emulator Paths (the DS's and the Xbox's).
        let command = match e["pathSetting"].as_str() {
            Some(setting) => setting_text(cx, setting),
            None => configuration::get(cx, crate::contrib::packs::EMULATOR_PATHS)
                .get(id)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_owned(),
        };
        if command.is_empty() {
            continue;
        }
        let address = match &connected {
            Some((address, hello)) if mcp["hello"].as_str() == Some(hello.as_str()) => {
                address.clone()
            }
            _ => {
                let template = mcp["debugServer"].as_str().unwrap_or_default();
                match template
                    .strip_prefix("${config:")
                    .and_then(|k| k.strip_suffix('}'))
                {
                    Some(key) => setting_text(cx, key),
                    None => template.to_owned(),
                }
            }
        };
        let args = mcp["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(|a| a.replace("${debugServer}", &address))
            .collect();
        out.push((
            id.to_owned(),
            command,
            args,
            mcp["description"].as_str().unwrap_or_default().to_owned(),
        ));
    }
    out
}

pub fn configurations(cx: &App) -> Vec<LaunchConfig> {
    if configuration::is_modified(cx, "console.launchConfigurations") {
        return parse(&configuration::get(cx, "console.launchConfigurations"));
    }
    // Every enabled console pack's, `${emulator:<id>}` filled with that emulator's path.
    parse(&Value::Array(crate::contrib::packs::launch_configurations(
        cx,
    )))
}

/// A setting as launch text: strings as they are, numbers and booleans written out, unset as empty.
fn setting_text(cx: &App, key: &str) -> String {
    match configuration::get(cx, key) {
        Value::String(s) => s,
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

/// What resolving needs that it does not have: a file the user picks (`${pickFile:<title>}`).
#[derive(Debug, PartialEq)]
pub enum Resolve {
    Done(Launch),
    NeedsFile(String),
    /// A settings file (`${settingsFile:...}`) that could not be written.
    Unsupported(String),
}

/// Fills a configuration's placeholders, as the web build's `resolveConfig`. `picked` holds files already chosen,
/// by their dialog title. `setting` reads a setting as text, `flag` as a checkbox, and `section_file` writes a
/// section's settings to a file for the emulator (`${settingsFile:<section>}`), giving its path.
pub fn resolve(
    config: &LaunchConfig,
    picked: &[(String, String)],
    setting: &dyn Fn(&str) -> String,
    flag: &dyn Fn(&str) -> bool,
    section_file: &dyn Fn(&str) -> Option<String>,
    workspace: &str,
) -> Resolve {
    let fill = |text: &str| -> Result<String, Resolve> {
        let mut out = text.replace("${workspaceFolder}", workspace);
        while let Some(start) = out.find("${config:") {
            let Some(len) = out[start..].find('}') else {
                break;
            };
            let key = out[start + 9..start + len].to_owned();
            out.replace_range(start..start + len + 1, &setting(&key));
        }
        while let Some(start) = out.find("${pickFile:") {
            let Some(len) = out[start..].find('}') else {
                break;
            };
            let title = out[start + 11..start + len].to_owned();
            match picked.iter().find(|(t, _)| *t == title) {
                Some((_, path)) => out.replace_range(start..start + len + 1, path),
                None => return Err(Resolve::NeedsFile(title)),
            }
        }
        Ok(out)
    };
    let program = match fill(&config.program) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let mut args: Vec<String> = Vec::new();
    for a in &config.args {
        // ${configFlag:<setting>:<flag>}: the flag when the setting is on, else nothing.
        if let Some(rest) = a
            .strip_prefix("${configFlag:")
            .and_then(|r| r.strip_suffix('}'))
        {
            if let Some((key, f)) = rest.split_once(':')
                && flag(key)
            {
                args.push(f.to_owned());
            }
            continue;
        }
        // ${settingsFile:<section>[:<setting>]}: with the setting off, nothing (and the flag before it goes too).
        if let Some(rest) = a
            .strip_prefix("${settingsFile:")
            .and_then(|r| r.strip_suffix('}'))
        {
            let (section, key) = rest
                .split_once(':')
                .map(|(s, k)| (s, Some(k)))
                .unwrap_or((rest, None));
            if key.is_some_and(|k| !flag(k)) {
                if args.last().is_some_and(|l| l.starts_with("--")) {
                    args.pop();
                }
                continue;
            }
            match section_file(section) {
                Some(path) => args.push(path),
                None => return Resolve::Unsupported(format!("the {section} settings file")),
            }
            continue;
        }
        let value = match fill(a) {
            Ok(v) => v,
            Err(r) => return r,
        };
        // An argument left empty by an unset setting is dropped, with its flag (a bare "--nvram").
        if value.is_empty() {
            if args.last().is_some_and(|l| l.starts_with("--")) {
                args.pop();
            }
            continue;
        }
        args.push(value);
    }
    let cwd = match config.cwd.as_deref().map(fill).transpose() {
        Ok(c) => c,
        Err(r) => return r,
    };
    Resolve::Done(Launch {
        name: config.name.clone(),
        program,
        args,
        cwd,
    })
}

/// Writes a settings section (`ps2Online`) as the JSON file the emulator reads (`--online-settings`), in the
/// temporary folder, as the web build's server does; the path, or None when it cannot be written.
fn write_section_file(cx: &App, section: &str) -> Option<String> {
    let name: String = section
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = std::env::temp_dir().join(format!("cds-{}-{name}.json", std::process::id()));
    std::fs::write(&path, configuration::section_json(cx, section)).ok()?;
    Some(path.display().to_string())
}

/// `${onlineServer:<service>:<flag>[:<setting>]}`: while Studio runs the online service `<service>`
/// (`ps2.ps2online`), the flag and the address of that server (the emulator then uses it in place of its own); the
/// setting named after it (`ps2Emulator.online`) then counts as off. With the
/// service stopped, nothing. Gives the arguments and the settings to treat as off.
pub fn apply_online_servers(
    args: &[String],
    running: &dyn Fn(&str) -> bool,
) -> (Vec<String>, Vec<String>) {
    let mut out = Vec::new();
    let mut off = Vec::new();
    for a in args {
        let Some(rest) = a
            .strip_prefix("${onlineServer:")
            .and_then(|r| r.strip_suffix('}'))
        else {
            out.push(a.clone());
            continue;
        };
        let mut parts = rest.splitn(3, ':');
        let (Some(service), Some(flag)) = (parts.next(), parts.next()) else {
            continue;
        };
        if running(service) {
            // Studio's server listens on every address, so the emulator on this PC reaches it on loopback; the
            // server's DNS sends the game on to its LAN address.
            out.push(flag.to_owned());
            out.push("127.0.0.1".to_owned());
            off.extend(parts.next().map(str::to_owned));
        }
    }
    (out, off)
}

/// `config` with its `${onlineServer:...}` arguments filled from the services Studio is running, and the settings
/// they turn off.
fn with_online_servers(config: &LaunchConfig, cx: &App) -> (LaunchConfig, Vec<String>) {
    let running = |key: &str| {
        crate::contrib::online::service::state(cx, key)
            .is_some_and(|s| s == crate::contrib::online::service::RunState::Running)
    };
    let (args, off) = apply_online_servers(&config.args, &running);
    (
        LaunchConfig {
            args,
            ..config.clone()
        },
        off,
    )
}

/// Fills `config`'s placeholders from the settings (no file dialogs), as a launch does: other programs Studio
/// starts the same way (a pack's online server) use it.
pub fn resolve_from_settings(config: &LaunchConfig, cx: &App) -> Resolve {
    let workspace = super::super::files::folder(cx)
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let setting = |k: &str| setting_text(cx, k);
    let (config, off) = with_online_servers(config, cx);
    let flag = |k: &str| !off.iter().any(|o| o == k) && configuration::get_bool(cx, k);
    let section_file = |section: &str| write_section_file(cx, section);
    resolve(&config, &[], &setting, &flag, &section_file, &workspace)
}

/// Resolves `config` (asking for the files it names) and launches it.
pub fn start(config: LaunchConfig, window: &mut Window, cx: &mut App) {
    start_with_files(config, Vec::new(), window, cx);
}

/// As `start`, with files chosen before (by what the configuration asks for): only others are asked for.
pub fn start_with_files(
    config: LaunchConfig,
    picked: Vec<(String, String)>,
    window: &mut Window,
    cx: &mut App,
) {
    start_with(config, picked, None, window, cx);
}

/// As `start`, for the configuration a console workspace makes: `path` is its file.
pub fn start_workspace(config: LaunchConfig, path: &Path, window: &mut Window, cx: &mut App) {
    start_with(config, Vec::new(), Some(path.to_owned()), window, cx);
}

/// The online services `args` asks for (`${onlineServer:<service>:<flag>[:<setting>]}`) whose setting is on (or
/// that name none): the emulator is given their address only while they run, so a launch starts them first.
pub fn wanted_online_services(args: &[String], on: &dyn Fn(&str) -> bool) -> Vec<String> {
    args.iter()
        .filter_map(|a| {
            let rest = a.strip_prefix("${onlineServer:")?.strip_suffix('}')?;
            let mut parts = rest.splitn(3, ':');
            let service = parts.next()?;
            parts.next()?;
            parts.next().is_none_or(on).then(|| service.to_owned())
        })
        .collect()
}

/// How long a launch waits for the online servers it starts.
const ONLINE_WAIT: std::time::Duration = std::time::Duration::from_secs(20);

/// Starts the online services `config` wants that are not running yet, and launches `config` once they run (or
/// fail, or [`ONLINE_WAIT`] passes: then without them). False when none had to be started.
fn start_online_first(
    config: &LaunchConfig,
    picked: &[(String, String)],
    workspace: Option<&Path>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    use crate::contrib::online::service::{self, RunState};
    let wanted = wanted_online_services(&config.args, &|k| configuration::get_bool(cx, k));
    let waiting: Vec<String> = wanted
        .into_iter()
        .filter(|key| service::state(cx, key) != Some(RunState::Running))
        .collect();
    if waiting.is_empty() {
        return false;
    }
    let services = service::services(cx);
    for key in &waiting {
        if service::state(cx, key) == Some(RunState::Starting) {
            continue;
        }
        if let Some(s) = services.iter().find(|s| &s.key == key) {
            crate::platform::output::log(
                cx,
                format!("Starting {} before \"{}\".", s.name, config.name),
            );
            service::start(s, cx);
        }
    }
    let (config, picked) = (config.clone(), picked.to_vec());
    let workspace = workspace.map(Path::to_owned);
    window
        .spawn(cx, async move |cx| {
            let started = std::time::Instant::now();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                let Ok(settled) = cx.update(|_, cx| {
                    waiting
                        .iter()
                        .all(|key| !matches!(service::state(cx, key), Some(RunState::Starting)))
                }) else {
                    return;
                };
                if settled || started.elapsed() > ONLINE_WAIT {
                    break;
                }
            }
            let _ = cx.update(|window, cx| {
                for key in &waiting {
                    if service::state(cx, key) != Some(RunState::Running) {
                        crate::platform::output::log(
                            cx,
                            format!(
                                "[warning] {key} is not running: \"{}\" starts without it.",
                                config.name
                            ),
                        );
                    }
                }
                launch_resolved(config, picked, workspace, window, cx);
            });
        })
        .detach();
    true
}

fn start_with(
    config: LaunchConfig,
    picked: Vec<(String, String)>,
    workspace: Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    if start_online_first(&config, &picked, workspace.as_deref(), window, cx) {
        return;
    }
    launch_resolved(config, picked, workspace, window, cx);
}

/// Resolves `config` with the online services as they are now, and launches it.
fn launch_resolved(
    config: LaunchConfig,
    picked: Vec<(String, String)>,
    workspace: Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    let folder = super::super::files::folder(cx)
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let result = {
        let setting = |k: &str| setting_text(cx, k);
        let (filled, off) = with_online_servers(&config, cx);
        let flag = |k: &str| !off.iter().any(|o| o == k) && configuration::get_bool(cx, k);
        let section_file = |section: &str| write_section_file(cx, section);
        resolve(&filled, &picked, &setting, &flag, &section_file, &folder)
    };
    match result {
        Resolve::Done(launch) => {
            if launch.program.is_empty() {
                crate::platform::output::log(
                    cx,
                    format!(
                        "[error] \"{}\" has no program: set its path in Settings (Ps2Emulator: Path).",
                        config.name
                    ),
                );
                return;
            }
            super::recent_games::launched(&config.name, &picked, workspace.as_deref(), cx);
            target::launch(launch, cx);
        }
        Resolve::Unsupported(what) => crate::platform::output::log(
            cx,
            format!(
                "[error] \"{}\" needs {what}, which could not be written to the temporary folder.",
                config.name
            ),
        ),
        Resolve::NeedsFile(title) => {
            let answer = crate::platform::dialogs::prompt_for_paths(
                cx,
                PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(title.clone().into()),
                },
            );
            window
                .spawn(cx, async move |cx| {
                    let Ok(Ok(Some(paths))) = answer.await else {
                        return;
                    };
                    let Some(path) = paths.into_iter().next() else {
                        return;
                    };
                    let mut picked = picked;
                    picked.push((title, path.display().to_string()));
                    let _ =
                        cx.update(|window, cx| start_with(config, picked, workspace, window, cx));
                })
                .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(args: &[&str]) -> LaunchConfig {
        LaunchConfig {
            name: "Ps2Emulator".into(),
            program: "${config:ps2Emulator.path}".into(),
            args: args.iter().map(|a| a.to_string()).collect(),
            cwd: None,
        }
    }

    fn settings(key: &str) -> String {
        match key {
            "ps2Emulator.path" => "C:\\ps2.exe".into(),
            "ps2Emulator.bios" => "bios.bin".into(),
            _ => String::new(),
        }
    }

    #[test]
    fn fills_settings_and_drops_empty_flags() {
        let c = config(&[
            "bios",
            "${config:ps2Emulator.bios}",
            "--nvram",
            "${config:ps2Emulator.nvram}",
            "${configFlag:ps2Emulator.fastBoot:--fast-boot}",
            "--port-file",
            "${portFile}",
        ]);
        let r = resolve(
            &c,
            &[],
            &settings,
            &|k| k == "ps2Emulator.fastBoot",
            &|_| None,
            "",
        );
        let Resolve::Done(launch) = r else {
            panic!("{r:?}")
        };
        assert_eq!(launch.program, "C:\\ps2.exe");
        assert_eq!(
            launch.args,
            [
                "bios",
                "bios.bin",
                "--fast-boot",
                "--port-file",
                "${portFile}"
            ]
        );
    }

    #[test]
    fn asks_for_picked_files_and_writes_settings_files() {
        let c = config(&[
            "--online-settings",
            "${settingsFile:ps2Online:ps2Emulator.online}",
            "--disc",
            "${pickFile:Choose a game disc}",
        ]);
        assert_eq!(c.files(), ["Choose a game disc"]);
        assert_eq!(
            resolve(&c, &[], &settings, &|_| false, &|_| None, ""),
            Resolve::NeedsFile("Choose a game disc".into())
        );
        let picked = [("Choose a game disc".to_owned(), "game.iso".to_owned())];
        let Resolve::Done(launch) = resolve(&c, &picked, &settings, &|_| false, &|_| None, "")
        else {
            panic!()
        };
        assert_eq!(launch.args, ["--disc", "game.iso"]);
        assert!(matches!(
            resolve(&c, &picked, &settings, &|_| true, &|_| None, ""),
            Resolve::Unsupported(_)
        ));
        // On, the section is written to a file and its path passed after the flag.
        let file = |section: &str| Some(format!("{section}.json"));
        let Resolve::Done(launch) = resolve(&c, &picked, &settings, &|_| true, &file, "") else {
            panic!()
        };
        assert_eq!(
            launch.args,
            ["--online-settings", "ps2Online.json", "--disc", "game.iso"]
        );
    }

    #[test]
    fn reads_the_ps2_packs_configurations() {
        let pack = crate::contrib::packs::for_console("ps2").unwrap();
        let configs = parse(&pack.manifest["contributes"]["launchConfigurations"]);
        assert!(configs.len() >= 2);
        assert!(
            configs
                .iter()
                .all(|c| c.args.iter().any(|a| a == "${portFile}"))
        );
    }

    #[test]
    fn online_server_replaces_the_built_in_servers_while_studio_runs_one() {
        let args: Vec<String> = [
            "${onlineServer:ps2.ps2online:--online-server:ps2Emulator.online}",
            "--disc",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        let (on, off) = apply_online_servers(&args, &|k| k == "ps2.ps2online");
        assert_eq!(on, ["--online-server", "127.0.0.1", "--disc"]);
        assert_eq!(off, ["ps2Emulator.online"]);
        let (stopped, off) = apply_online_servers(&args, &|_| false);
        assert_eq!(stopped, ["--disc"]);
        assert!(off.is_empty());
    }

    #[test]
    fn a_launch_wants_the_online_servers_whose_setting_is_on() {
        let args: Vec<String> = [
            "${onlineServer:ps2.ps2online:--online-server:ps2Emulator.online}",
            "${onlineServer:ps2.other:--other}",
            "--disc",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        assert_eq!(
            wanted_online_services(&args, &|k| k == "ps2Emulator.online"),
            ["ps2.ps2online", "ps2.other"]
        );
        assert_eq!(wanted_online_services(&args, &|_| false), ["ps2.other"]);
    }
}
