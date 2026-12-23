//! A game's online servers, run by Studio. A console pack declares them (`contributes.onlineServices`): the program
//! that runs them (as its own process, `ps2-online.exe` for the PS2's Medius games), its arguments with the launch
//! placeholders (`${config:...}`, `${settingsFile:<section>}`, `${portFile}`, and `${dirOf:<setting>}`, the folder of
//! a path setting), the settings it reads, the protocol its packets are labelled with and the Output channel its log
//! goes to. Studio starts it, waits for the port it reports in the port file, then talks to it on that control port:
//! `ps2debug.v1.Online` (its servers' state and log) and `ps2debug.v1.Network` (its own traffic, for the Packet
//! Viewer). Consoles (real ones, other emulators, Ps2Emulator with `--online-server`) reach it on the network.
//!
//! Until the standalone server exists for a pack, the Online Servers view also shows the online servers of the
//! emulator Studio is connected to, when it runs them itself.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{App, AsyncApp, Global};
use serde_json::Value;

use crate::{
    contrib::console::{
        self, LaunchConfig, Resolve,
        cdp::{self, Cdp, ps2pb},
        target,
    },
    platform::{configuration, output},
};

/// How long a server has to report its control port.
const PORT_FILE_WAIT: Duration = Duration::from_secs(20);

/// One online service a pack declares.
#[derive(Clone, Debug, PartialEq)]
pub struct OnlineService {
    /// `<pack>.<id>`, unique across packs.
    pub key: String,
    pub pack: String,
    pub name: String,
    pub description: String,
    pub program: String,
    /// Tried when `program` resolves to nothing ("${dirOf:ps2Emulator.path}/ps2-online.exe").
    pub default_program: Option<String>,
    pub args: Vec<String>,
    /// The Settings section its settings are in (opened from the view).
    pub settings: Option<String>,
    /// How its packets are labelled in the Packet Viewer ("medius").
    pub protocol: Option<String>,
    /// The Output channel its log goes to.
    pub log_channel: String,
}

/// The services a pack's manifest declares.
pub fn services_from(pack_id: &str, manifest: &Value) -> Vec<OnlineService> {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    manifest["contributes"]["onlineServices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let id = text(s, "id");
            let program = text(s, "program");
            if id.is_empty() || program.is_empty() {
                return None;
            }
            let name = Some(text(s, "name"))
                .filter(|n| !n.is_empty())
                .unwrap_or(id.clone());
            Some(OnlineService {
                key: format!("{pack_id}.{id}"),
                pack: pack_id.to_owned(),
                description: text(s, "description"),
                program,
                default_program: Some(text(s, "defaultProgram")).filter(|p| !p.is_empty()),
                args: s["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(str::to_owned))
                    .collect(),
                settings: Some(text(s, "settings")).filter(|p| !p.is_empty()),
                protocol: Some(text(s, "protocol")).filter(|p| !p.is_empty()),
                log_channel: Some(text(s, "logChannel"))
                    .filter(|p| !p.is_empty())
                    .unwrap_or_else(|| name.clone()),
                name,
            })
        })
        .collect()
}

/// Every enabled pack's online services.
pub fn services(cx: &App) -> Vec<OnlineService> {
    crate::contrib::packs::active(cx)
        .iter()
        .flat_map(|p| services_from(&p.id, &p.manifest))
        .collect()
}

/// `${dirOf:<setting>}`: the folder of the path a setting holds (empty when it holds none).
fn fill_dir_of(text: &str, cx: &App) -> String {
    let mut out = text.to_owned();
    while let Some(start) = out.find("${dirOf:") {
        let Some(len) = out[start..].find('}') else {
            break;
        };
        let key = out[start + 8..start + len].to_owned();
        let path = configuration::get_string(cx, &key).to_string();
        let dir = Path::new(&path)
            .parent()
            .filter(|_| !path.is_empty())
            .map(|d| d.display().to_string())
            .unwrap_or_default();
        // A missing folder leaves the whole value empty, so it falls through to nothing.
        if dir.is_empty() {
            return String::new();
        }
        out.replace_range(start..start + len + 1, &dir);
    }
    out
}

/// The command line that runs `service`: its program (or its default) and arguments, placeholders filled; the
/// error says what is missing.
pub fn command_line(service: &OnlineService, cx: &App) -> Result<(String, Vec<String>), String> {
    let mut last_error = String::new();
    for program in std::iter::once(service.program.clone()).chain(service.default_program.clone()) {
        let config = LaunchConfig {
            name: service.name.clone(),
            program: fill_dir_of(&program, cx),
            args: service.args.iter().map(|a| fill_dir_of(a, cx)).collect(),
            cwd: None,
        };
        match console::resolve_from_settings(&config, cx) {
            Resolve::Done(launch) if !launch.program.is_empty() => {
                // A path joined with `/` in the manifest, in Windows' own separators.
                let program = if cfg!(windows) {
                    launch.program.replace('/', "\\")
                } else {
                    launch.program
                };
                if Path::new(&program).is_file() {
                    return Ok((program, launch.args));
                }
                last_error = format!("{program} was not found.");
            }
            Resolve::Done(_) => {}
            Resolve::NeedsFile(title) => last_error = format!("It asks for a file ({title})."),
            Resolve::Unsupported(what) => last_error = format!("It needs {what}."),
        }
    }
    Err(if last_error.is_empty() {
        format!(
            "Set where the {} server program is in Settings{}.",
            service.name,
            service
                .settings
                .as_deref()
                .map(|s| format!(" ({s})"))
                .unwrap_or_default()
        )
    } else {
        last_error
    })
}

// ── Running servers ──────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
pub enum RunState {
    Starting,
    Running,
    Stopped(Option<i32>),
    Failed(String),
}

struct Running {
    state: RunState,
    child: Option<Arc<Mutex<Child>>>,
    port_file: Option<PathBuf>,
    control: Option<Cdp>,
    /// Bumped on each start, so a stale start's callbacks are ignored.
    generation: u64,
    started: Instant,
}

#[derive(Default)]
struct Servers(HashMap<String, Running>);
impl Global for Servers {}

pub fn state(cx: &App, key: &str) -> Option<RunState> {
    cx.try_global::<Servers>()?
        .0
        .get(key)
        .map(|r| r.state.clone())
}

/// The control channel of `key`'s server while it runs.
pub fn control(cx: &App, key: &str) -> Option<Cdp> {
    cx.try_global::<Servers>()?
        .0
        .get(key)
        .filter(|r| r.state == RunState::Running)
        .and_then(|r| r.control.clone())
}

/// How long `key`'s server has been running.
pub fn uptime(cx: &App, key: &str) -> Option<Duration> {
    cx.try_global::<Servers>()?
        .0
        .get(key)
        .filter(|r| r.state == RunState::Running)
        .map(|r| r.started.elapsed())
}

/// Where a service's status comes from: its own server while it runs, else the connected emulator (which runs
/// online servers in-process in versions before the standalone server).
pub fn status_source(cx: &App, key: &str) -> Option<(Cdp, bool)> {
    if let Some(c) = control(cx, key) {
        return Some((c, true));
    }
    target::is_connected(cx)
        .then(|| target::connection(cx))
        .flatten()
        .map(|c| (c, false))
}

/// A server Studio cannot reach has failed, and is not left running unseen.
fn give_up(cx: &mut App, key: &str, generation: u64, why: String) {
    let ours = cx
        .try_global::<Servers>()
        .and_then(|s| s.0.get(key))
        .is_some_and(|r| r.generation == generation && r.state == RunState::Starting);
    if !ours {
        return;
    }
    stop(key, cx);
    if let Some(r) = cx.default_global::<Servers>().0.get_mut(key) {
        r.state = RunState::Failed(why);
    }
    cx.refresh_windows();
}

/// A log line as the output channel shows it: `2026-12-02 10:15:03.120 [info] [MAS] text`.
pub fn format_line(line: &ps2pb::OnlineLogLine) -> String {
    let secs = (line.time_ms / 1000) as i64;
    let ms = line.time_ms % 1000;
    let local = chrono_like(secs);
    format!(
        "{local}.{ms:03} [{}] [{}] {}",
        line.level, line.server, line.text
    )
}

/// `YYYY-MM-DD HH:MM:SS` in local time for a Unix time.
fn chrono_like(secs: i64) -> String {
    // The workbench's own timestamp shows local time; this reuses its offset.
    let offset = output::local_offset_seconds();
    let t = secs + offset;
    let days = t.div_euclid(86_400);
    let rem = t.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// The calendar date of a day count since 1970-01-01 (Howard Hinnant's algorithm).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Starts `service`'s server. One still running is stopped first, and has let go of its ports before the new one
/// starts.
pub fn start(service: &OnlineService, cx: &mut App) {
    let Some(old) = let_go(&service.key, cx) else {
        return launch(service, cx);
    };
    let Some(generation) = cx
        .default_global::<Servers>()
        .0
        .get_mut(&service.key)
        .map(|r| {
            r.generation += 1;
            r.state = RunState::Starting;
            r.generation
        })
    else {
        return;
    };
    cx.refresh_windows();
    let service = service.clone();
    let ended = cx.background_executor().spawn(async move { end(&old) });
    cx.spawn(async move |cx: &mut AsyncApp| {
        ended.await;
        cx.update(|cx| {
            let wanted = cx
                .try_global::<Servers>()
                .and_then(|s| s.0.get(&service.key))
                .is_some_and(|r| r.generation == generation && r.state == RunState::Starting);
            if wanted {
                launch(&service, cx);
            }
        });
    })
    .detach();
}

/// Its process, then its control channel and its log.
fn launch(service: &OnlineService, cx: &mut App) {
    let channel = service.log_channel.clone();
    let (program, args) = match command_line(service, cx) {
        Ok(c) => c,
        Err(e) => {
            output::append(
                cx,
                &channel,
                format!("[error] Could not start {}: {e}", service.name),
            );
            let servers = cx.default_global::<Servers>();
            let generation = servers
                .0
                .get(&service.key)
                .map(|r| r.generation + 1)
                .unwrap_or(1);
            servers.0.insert(
                service.key.clone(),
                Running {
                    state: RunState::Failed(e),
                    child: None,
                    port_file: None,
                    control: None,
                    generation,
                    started: Instant::now(),
                },
            );
            cx.refresh_windows();
            return;
        }
    };
    let servers = cx.default_global::<Servers>();
    let generation = servers
        .0
        .get(&service.key)
        .map(|r| r.generation + 1)
        .unwrap_or(1);
    let port_file = std::env::temp_dir().join(format!(
        "cds-online-{}-{}-{generation}.json",
        std::process::id(),
        service.key.replace('.', "-")
    ));
    let _ = std::fs::remove_file(&port_file);
    let args: Vec<String> = args
        .iter()
        .map(|a| a.replace("${portFile}", &port_file.display().to_string()))
        .collect();
    output::append(cx, &channel, format!("> {program} {}", args.join(" ")));
    let mut command = Command::new(&program);
    command
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::piped());
    if let Some(dir) = Path::new(&program).parent() {
        command.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            output::append(
                cx,
                &channel,
                format!("[error] Could not start {program}: {e}"),
            );
            cx.default_global::<Servers>().0.insert(
                service.key.clone(),
                Running {
                    state: RunState::Failed(format!("{program}: {e}")),
                    child: None,
                    port_file: None,
                    control: None,
                    generation,
                    started: Instant::now(),
                },
            );
            cx.refresh_windows();
            return;
        }
    };
    // Its output, line by line, into its channel; and its exit.
    let (tx, mut rx) = mpsc::unbounded::<Result<String, Option<i32>>>();
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.unbounded_send(Ok(line)).is_err() {
                    break;
                }
            }
        });
    }
    let child = Arc::new(Mutex::new(child));
    let waiter = child.clone();
    std::thread::spawn(move || {
        loop {
            let status = waiter.lock().map(|mut c| c.try_wait()).unwrap_or(Ok(None));
            match status {
                Ok(Some(status)) => {
                    let _ = tx.unbounded_send(Err(status.code()));
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(250)),
                Err(_) => break,
            }
        }
    });
    cx.default_global::<Servers>().0.insert(
        service.key.clone(),
        Running {
            state: RunState::Starting,
            child: Some(child),
            port_file: Some(port_file.clone()),
            control: None,
            generation,
            started: Instant::now(),
        },
    );
    cx.refresh_windows();

    let key = service.key.clone();
    let out_channel = channel.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(message) = rx.next().await {
            cx.update(|cx| match message {
                // The process's own output: the log stream carries the servers' lines once connected.
                Ok(line) => {
                    if control(cx, &key).is_none() {
                        output::append(cx, &out_channel, line);
                    }
                }
                Err(code) => {
                    output::append(
                        cx,
                        &out_channel,
                        format!(
                            "(the server exited with code {})",
                            code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())
                        ),
                    );
                    if let Some(r) = cx.default_global::<Servers>().0.get_mut(&key)
                        && r.generation == generation
                    {
                        // Stopped (or given up on) by Studio: how its process ended says nothing more.
                        if matches!(r.state, RunState::Starting | RunState::Running) {
                            r.state = match code {
                                Some(0) | None => RunState::Stopped(code),
                                Some(c) => RunState::Failed(format!("It exited with code {c}.")),
                            };
                        }
                        r.control = None;
                        r.child = None;
                    }
                    cx.refresh_windows();
                }
            });
        }
    })
    .detach();

    // Wait for the port file, then open the control channel and follow the log.
    let key = service.key.clone();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let deadline = Instant::now() + PORT_FILE_WAIT;
        while Instant::now() < deadline {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let still = cx.update(|cx| {
                cx.try_global::<Servers>()
                    .and_then(|s| s.0.get(&key))
                    .is_some_and(|r| r.generation == generation && r.state == RunState::Starting)
            });
            if !still {
                return;
            }
            let Some(port) = std::fs::read_to_string(&port_file)
                .ok()
                .as_deref()
                .and_then(target::read_port)
            else {
                continue;
            };
            let opened = cdp::run(Cdp::open(format!("127.0.0.1:{port}"))).await;
            match opened {
                Ok(Ok(c)) => {
                    cx.update(|cx| {
                        if let Some(r) = cx.default_global::<Servers>().0.get_mut(&key)
                            && r.generation == generation
                        {
                            r.control = Some(c.clone());
                            r.state = RunState::Running;
                            r.started = Instant::now();
                        }
                        output::append(
                            cx,
                            &channel,
                            format!("Connected to the server's control port {port}."),
                        );
                        cx.refresh_windows();
                    });
                    follow_log(c, channel.clone(), cx);
                }
                Ok(Err(e)) | Err(e) => {
                    cx.update(|cx| give_up(cx, &key, generation, e));
                }
            }
            return;
        }
        cx.update(|cx| {
            give_up(
                cx,
                &key,
                generation,
                "The server did not report its control port within 20 seconds.".into(),
            )
        });
    })
    .detach();
}

/// The servers' log (with what was logged so far) into `channel`, while the channel to them lasts.
fn follow_log(c: Cdp, channel: String, cx: &mut AsyncApp) {
    let (tx, mut rx) = mpsc::unbounded::<String>();
    cdp::spawn(async move {
        let Ok(stream) = c
            .online_client()
            .log(ps2pb::OnlineLogRequest { backlog: true })
            .await
        else {
            return;
        };
        let mut stream = stream.into_inner();
        while let Some(Ok(line)) = stream.next().await {
            if tx.unbounded_send(format_line(&line)).is_err() {
                break;
            }
        }
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(line) = rx.next().await {
            cx.update(|cx| output::append(cx, &channel, line));
        }
    })
    .detach();
}

/// Takes `key`'s process out of its hands: no longer running as far as Studio shows, but still to be ended.
fn let_go(key: &str, cx: &mut App) -> Option<Arc<Mutex<Child>>> {
    let r = cx.default_global::<Servers>().0.get_mut(key)?;
    r.control = None;
    if let Some(path) = r.port_file.take() {
        let _ = std::fs::remove_file(path);
    }
    if matches!(r.state, RunState::Starting | RunState::Running) {
        r.state = RunState::Stopped(None);
    }
    r.child.take()
}

/// Ends a server's process: closes its input (it shuts down cleanly), then ends it if it is still there after two
/// seconds. This waits, so not on the UI thread.
fn end(child: &Mutex<Child>) {
    let Ok(mut child) = child.lock() else { return };
    drop(child.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Stops `key`'s server, without waiting for it.
pub fn stop(key: &str, cx: &mut App) {
    if let Some(child) = let_go(key, cx) {
        std::thread::spawn(move || end(&child));
    }
    cx.refresh_windows();
}

/// Stops every server and waits for them (Studio is closing).
pub fn stop_all(cx: &mut App) {
    let keys: Vec<String> = cx
        .try_global::<Servers>()
        .map(|s| s.0.keys().cloned().collect())
        .unwrap_or_default();
    let ending: Vec<_> = keys
        .iter()
        .filter_map(|key| let_go(key, cx))
        .map(|child| std::thread::spawn(move || end(&child)))
        .collect();
    for thread in ending {
        let _ = thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_packs_online_services() {
        let manifest: Value =
            serde_json::from_str(include_str!("../../../../packs/ps2/console.json")).unwrap();
        let list = services_from("ps2", &manifest);
        assert_eq!(list.len(), 1);
        let s = &list[0];
        assert_eq!(s.key, "ps2.ps2online");
        assert_eq!(s.protocol.as_deref(), Some("medius"));
        assert_eq!(s.log_channel, "PS2 Online");
        assert!(s.args.iter().any(|a| a == "${portFile}"));
        assert!(
            s.args
                .iter()
                .any(|a| a.starts_with("${settingsFile:ps2Online"))
        );
        assert!(services_from("nds", &serde_json::json!({})).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_server_ends_when_its_input_closes() {
        // sort reads its input to the end, as a server waits on its own.
        let child = std::process::Command::new("sort")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let child = Mutex::new(child);
        end(&child);
        let status = child.lock().unwrap().try_wait().unwrap();
        assert!(status.is_some_and(|s| s.success()));
    }

    #[test]
    fn dates_log_lines() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_802), (2026, 12, 15));
    }
}
