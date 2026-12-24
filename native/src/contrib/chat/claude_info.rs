//! What Claude Code, Codex or Gemini CLI offers for the open folder and account (`server/src/chat/capabilities.ts`,
//! `web/src/contrib/chat/claudeInfo.ts`): its models, each with the exact model it runs and the effort levels it
//! takes, its agents and its commands (skills). Claude Code reports these in its answer to the control channel's
//! `initialize` request, so this starts it briefly, asks, and stops it; asked again when the account, Claude Code's
//! path or the folder changes, once it was updated, and after a few minutes. Codex and Gemini CLI are asked for
//! their models the same way.
//!
//! Each lists the models it knew of when it was released: an old one leaves the new models out. So its newest version is
//! looked up too (npm's registry, a few times a day), and the chat offers to update it.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant, SystemTime},
};

use gpui_kit::{App, Global, PromptLevel, Window};
use serde_json::{Value, json};

use super::{
    accounts::Auth,
    codex,
    engine::{self, Engine, Launch},
    gemini,
    session::{find_claude_cli, home},
};
use crate::{
    base::http,
    platform::{configuration, dialogs, notifications},
};

const TTL: Duration = Duration::from_secs(5 * 60);
const RETRY: Duration = Duration::from_secs(5);
/// How often the newest version is looked up.
const LOOK_UP: Duration = Duration::from_secs(6 * 60 * 60);
/// How long an update may take that is waited for.
const UPDATE: Duration = Duration::from_secs(10 * 60);

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// What --model takes: an alias (`opus`) or a full name.
    pub value: String,
    /// The exact model it runs: `claude-opus-5-5`.
    pub resolved: String,
    pub display_name: String,
    pub description: String,
    pub effort_levels: Vec<String>,
}

#[derive(Default)]
struct All(HashMap<&'static str, Caps>);

impl Global for All {}

fn caps(engine: Engine, cx: &mut App) -> &mut Caps {
    cx.default_global::<All>().0.entry(engine.id()).or_default()
}

fn known(engine: Engine, cx: &App) -> Option<&Caps> {
    cx.try_global::<All>()?.0.get(engine.id())
}

#[derive(Default)]
struct Caps {
    /// What the answer depends on: the program's path, the folder and the account.
    key: String,
    answer: Option<Value>,
    error: Option<String>,
    loading: bool,
    at: Option<Instant>,
    /// The program that was asked, and when its file was written: an update changes it.
    program: Option<(PathBuf, Option<SystemTime>)>,
    installed: Option<Installed>,
    newest: Option<String>,
    looked_up: Option<Instant>,
}

#[derive(Clone, Debug, PartialEq)]
struct Installed {
    program: PathBuf,
    version: String,
    /// What updates it, to run in a terminal; none when it was put there by hand.
    update: Option<String>,
}

fn written(path: &Path) -> Option<SystemTime> {
    path.metadata().and_then(|m| m.modified()).ok()
}

/// "2.1.289" as numbers to compare; none when it is not one.
fn numbers(version: &str) -> Option<Vec<u64>> {
    version.split('.').map(|n| n.parse().ok()).collect()
}

fn is_newer(newest: &str, installed: &str) -> bool {
    matches!((numbers(newest), numbers(installed)), (Some(n), Some(i)) if n > i)
}

/// The newest version of `engine`'s program; none while offline.
fn look_up(engine: Engine) -> Option<String> {
    let newest = format!("https://registry.npmjs.org/{}/latest", engine.package());
    let mut response = http::agent().get(&newest).call().ok()?;
    if !response.status().is_success() {
        return None;
    }
    let answer: Value = serde_json::from_str(&response.body_mut().read_to_string().ok()?).ok()?;
    let version = answer["version"].as_str()?;
    numbers(version).map(|_| version.to_owned())
}

/// What updates the program, to run in a terminal. npm's is not asked to replace itself: Windows does not let a program
/// that runs be replaced. Gemini CLI has no command for it.
fn update_command(engine: Engine, launch: &Launch) -> Option<String> {
    let path = launch.shown();
    if Path::new(&path)
        .components()
        .any(|c| c.as_os_str() == "node_modules")
    {
        return Some(format!("npm install -g {}@latest", engine.package()));
    }
    let is_program = launch.args.is_empty() && engine != Engine::Gemini;
    is_program.then(|| format!("& '{}' update", path.replace('\'', "''")))
}

pub fn parse_models(answer: &Value) -> Vec<Model> {
    let text = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    answer
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let value = m.get("value").and_then(Value::as_str)?.to_owned();
            let or_value = |s: String| if s.is_empty() { value.clone() } else { s };
            Some(Model {
                resolved: or_value(text(m, "resolvedModel")),
                display_name: or_value(text(m, "displayName")),
                description: text(m, "description"),
                effort_levels: m
                    .get("supportedEffortLevels")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.as_str().map(str::to_owned))
                    .collect(),
                value,
            })
        })
        .collect()
}

/// Starts Claude Code, asks `initialize`, and stops it (20 seconds at most).
fn probe(path: PathBuf, cwd: PathBuf, auth: Auth) -> Result<Value, String> {
    let mut command = Command::new(&path);
    command
        .args([
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            "--permission-prompt-tool",
            "stdio",
            "--no-session-persistence",
        ])
        .current_dir(&cwd)
        .env("CLAUDE_CODE_ENTRYPOINT", "code-designer")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("ANTHROPIC_AUTH_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    match auth {
        Auth::ApiKey(key) => {
            command.env("ANTHROPIC_API_KEY", key);
        }
        Auth::Subscription(Some(dir)) => {
            command.env("CLAUDE_CONFIG_DIR", dir);
        }
        Auth::Subscription(None) => {}
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Claude Code could not start: {e}"))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err("Claude Code could not start.".into());
    };
    let request = json!({ "type": "control_request", "request_id": "capabilities", "request": { "subtype": "initialize", "hooks": null } });
    let _ = writeln!(stdin, "{request}");
    let _ = stdin.flush();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(message) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let response = message.get("response");
            if message.get("type").and_then(Value::as_str) == Some("control_response")
                && response
                    .and_then(|r| r.get("request_id"))
                    .and_then(Value::as_str)
                    == Some("capabilities")
            {
                let _ = tx.send(
                    response
                        .and_then(|r| r.get("response"))
                        .cloned()
                        .unwrap_or(json!({})),
                );
                return;
            }
        }
    });
    let answer = rx.recv_timeout(Duration::from_secs(20));
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    answer.map_err(|_| "Claude Code did not answer within 20 seconds.".into())
}

/// Asks Codex which models there are (it tells them signed out, too).
fn probe_codex(launch: Launch, cwd: PathBuf) -> Result<Value, String> {
    let mut command = launch.command();
    command.arg("app-server").current_dir(cwd);
    let answers = ask(command, &[("model/list", json!({}))])?;
    Ok(codex::capabilities(&answers[0]))
}

/// Asks Codex who is signed in: `account/read`'s answer.
pub fn codex_account(launch: &Launch) -> Result<Value, String> {
    let mut command = launch.command();
    command.arg("app-server").current_dir(home());
    Ok(ask(command, &[("account/read", json!({}))])?.remove(0))
}

/// Begins a conversation with Gemini CLI, which tells its models then, and leaves it at that.
fn probe_gemini(launch: Launch, cwd: PathBuf, key: Option<String>) -> Result<Value, String> {
    let mut command = launch.command();
    command
        .arg("--acp")
        .env("GEMINI_CLI_NO_RELAUNCH", "true")
        .current_dir(&cwd);
    if let Some(key) = key {
        command.env("GEMINI_API_KEY", key);
    }
    let answers = ask(
        command,
        &[("session/new", json!({ "cwd": cwd, "mcpServers": [] }))],
    )?;
    Ok(gemini::capabilities(&answers[0]["models"]))
}

/// Starts a program that speaks JSON-RPC, greets it, asks these one after another, and stops it (20 seconds at most).
fn ask(mut command: Command, questions: &[(&str, Value)]) -> Result<Vec<Value>, String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("it could not start: {e}"))?;
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err("it could not start.".into());
    };
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Ok(message) = serde_json::from_str::<Value>(&line)
                && message.get("method").is_none()
                && tx.send(message).is_err()
            {
                return;
            }
        }
    });
    // Each program takes what of this is its own.
    let greeting = json!({
        "protocolVersion": 1,
        "clientInfo": { "name": "code-designer-studio", "title": "Code Designer Studio", "version": env!("CARGO_PKG_VERSION") },
        "clientCapabilities": {},
        "capabilities": { "experimentalApi": true, "requestAttestation": false },
    });
    let end = Instant::now() + Duration::from_secs(20);
    let run = || -> Result<Vec<Value>, String> {
        let mut answers = Vec::new();
        for (id, (method, params)) in std::iter::once(&("initialize", greeting))
            .chain(questions)
            .enumerate()
        {
            let question =
                json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
            writeln!(stdin, "{question}")
                .and_then(|()| stdin.flush())
                .map_err(|e| format!("it stopped: {e}"))?;
            let answer = loop {
                let left = end.saturating_duration_since(Instant::now());
                match rx.recv_timeout(left) {
                    Ok(m) if m["id"] == id => break m,
                    Ok(_) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        return Err("it did not answer within 20 seconds.".into());
                    }
                    Err(_) => return Err("it stopped without an answer.".into()),
                }
            };
            if let Some(e) = answer.get("error") {
                return Err(engine::text(e, "message"));
            }
            if id == 0 {
                // Gemini CLI has no use for it, and says nothing.
                let _ = writeln!(
                    stdin,
                    "{}",
                    json!({ "jsonrpc": "2.0", "method": "initialized" })
                );
            } else {
                answers.push(answer["result"].clone());
            }
        }
        Ok(answers)
    };
    let answers = run();
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    answers
}

fn key(engine: Engine, cx: &App) -> String {
    let account = match engine {
        Engine::Claude => configuration::get_string(cx, "chat.claude.account").to_string(),
        _ => String::new(),
    };
    format!(
        "{}|{}|{account}",
        configuration::get_string(cx, engine.path_key()),
        crate::contrib::files::folder(cx)
            .map(|p| p.display().to_string().to_lowercase())
            .unwrap_or_default(),
    )
}

/// Asks when there is no answer for the account and folder yet, or it is old (views call this).
pub fn ensure(engine: Engine, cx: &mut App) {
    let key = key(engine, cx);
    let caps = caps(engine, cx);
    let valid = match engine {
        _ if caps.error.is_none() => TTL,
        Engine::Claude => RETRY,
        // Gemini CLI takes a while to say that it has no sign-in: not asked as often.
        _ => RETRY * 6,
    };
    let updated = caps.error.is_none()
        && caps
            .program
            .as_ref()
            .is_some_and(|(path, at)| written(path) != *at);
    let fresh = caps.key == key && !updated && caps.at.is_some_and(|at| at.elapsed() < valid);
    if caps.loading || fresh {
        return;
    }
    load(engine, cx, key);
}

/// Asks again now (Agents & Skills' Refresh).
pub fn reload(engine: Engine, cx: &mut App) {
    let key = key(engine, cx);
    load(engine, cx, key);
}

/// A program to ask, ready to run in the background.
type Probe = Box<dyn FnOnce(PathBuf) -> Result<Value, String> + Send>;

/// How `engine`'s program is started, when it is here.
fn launch(engine: Engine, cx: &App) -> Option<Launch> {
    let path = configuration::get_string(cx, engine.path_key()).to_string();
    let path = (!path.is_empty()).then(|| PathBuf::from(&path));
    match engine {
        Engine::Claude => find_claude_cli(path.as_deref()).map(Launch::of),
        _ => engine::find(engine, path.as_deref()),
    }
}

fn prepare(engine: Engine, launch: Launch, cx: &App) -> Result<Probe, String> {
    Ok(match engine {
        Engine::Claude => {
            let auth = super::accounts::chat_auth(cx)?;
            Box::new(move |cwd| probe(launch.program, cwd, auth))
        }
        Engine::ChatGpt => Box::new(move |cwd| probe_codex(launch, cwd)),
        Engine::Gemini => {
            let key = super::accounts::gemini_key()?;
            Box::new(move |cwd| probe_gemini(launch, cwd, key))
        }
    })
}

/// Reads which version is installed, and looks up the newest when that was not done for a while (Accounts calls this for
/// each).
pub fn check_version(engine: Engine, cx: &mut App) {
    if cfg!(test) {
        return;
    }
    let Some(launch) = launch(engine, cx) else {
        caps(engine, cx).installed = None;
        return;
    };
    let caps_now = caps(engine, cx);
    let due = caps_now.looked_up.is_none_or(|at| at.elapsed() > LOOK_UP);
    if due {
        caps_now.looked_up = Some(Instant::now());
    }
    let task = cx.background_executor().spawn(async move {
        let installed = launch.version().map(|version| Installed {
            program: launch.shown().into(),
            update: update_command(engine, &launch),
            version,
        });
        (installed, due.then(|| look_up(engine)))
    });
    cx.spawn(async move |cx| {
        let (installed, newest) = task.await;
        cx.update(|cx| {
            let caps = caps(engine, cx);
            caps.installed = installed;
            match newest {
                Some(Some(v)) => caps.newest = Some(v),
                // Offline: the next time again.
                Some(None) => caps.looked_up = None,
                None => {}
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

fn load(engine: Engine, cx: &mut App, key: String) {
    let launch = launch(engine, cx);
    let program = launch.as_ref().map(|l| PathBuf::from(l.shown()));
    let probe = launch
        .ok_or_else(|| format!("{} is not installed.", engine.program()))
        .and_then(|l| prepare(engine, l, cx));
    let probe = match probe {
        Ok(p) => p,
        Err(e) => {
            let caps = caps(engine, cx);
            caps.key = key;
            caps.error = Some(e);
            caps.at = Some(Instant::now());
            return;
        }
    };
    let cwd = crate::contrib::files::folder(cx)
        .filter(|p| p.is_dir())
        .unwrap_or_else(home);
    {
        let caps = caps(engine, cx);
        // Another account's or folder's answer is not this one's.
        if caps.key != key {
            caps.answer = None;
        }
        caps.key = key.clone();
        caps.loading = true;
        caps.program = program.map(|p| (p.clone(), written(&p)));
    }
    check_version(engine, cx);
    let task = cx.background_executor().spawn(async move { probe(cwd) });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let caps = caps(engine, cx);
            if caps.key != key {
                return;
            }
            caps.loading = false;
            caps.at = Some(Instant::now());
            match result {
                Ok(answer) => {
                    caps.answer = Some(answer);
                    caps.error = None;
                }
                Err(e) => caps.error = Some(e),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// The answer for this account and folder: the running chat's own when it has one, else the probe's.
pub fn answer(engine: Engine, cx: &App) -> Option<Value> {
    let probed = known(engine, cx)
        .filter(|c| c.key == key(engine, cx))
        .and_then(|c| c.answer.clone());
    super::session_capabilities(engine, cx).or(probed)
}

/// The models `engine` offers. A chat that has run since before its program was updated still has the old list, so
/// the newer answer comes first.
pub fn models(engine: Engine, cx: &App) -> Vec<Model> {
    let probed = known(engine, cx)
        .filter(|c| c.key == key(engine, cx))
        .and_then(|c| c.answer.as_ref())
        .map(parse_models)
        .unwrap_or_default();
    if probed.is_empty() {
        return answer(engine, cx)
            .map(|a| parse_models(&a))
            .unwrap_or_default();
    }
    probed
}

/// The installed version of `engine`'s program, once it was read.
pub fn version(engine: Engine, cx: &App) -> Option<String> {
    Some(known(engine, cx)?.installed.as_ref()?.version.clone())
}

/// The installed version of `engine`'s program and the newest, when that is newer and there is a way to get it.
pub fn update(engine: Engine, cx: &App) -> Option<(String, String)> {
    let caps = known(engine, cx)?;
    let installed = caps.installed.as_ref().filter(|i| i.update.is_some())?;
    let newest = caps.newest.clone()?;
    is_newer(&newest, &installed.version).then(|| (installed.version.clone(), newest))
}

/// Asks, then updates the program in a terminal. No chat may run it meanwhile, or its file cannot be replaced.
pub fn run_update(engine: Engine, window: &mut Window, cx: &mut App) {
    let Some((installed, newest)) = update(engine, cx) else {
        return;
    };
    let known = known(engine, cx).and_then(|c| c.installed.clone());
    let Some((program, command)) = known.and_then(|i| Some((i.program, i.update?))) else {
        return;
    };
    let answer = dialogs::prompt(
        window,
        cx,
        PromptLevel::Info,
        &format!("Update {} from {installed} to {newest}?", engine.program()),
        Some(&format!(
            "It is updated for your terminals too. This runs in a terminal: {command}"
        )),
        &["Update", "Cancel"],
    );
    window
        .spawn(cx, async move |cx| {
            if answer.await != Ok(0) {
                return;
            }
            let before = written(&program);
            let began = cx.update(|window, cx| {
                let began = super::stop_idle_chats(engine, cx);
                if began {
                    crate::contrib::terminal::run_in_new_terminal(None, &command, window, cx);
                } else {
                    notifications::info(
                        cx,
                        format!(
                            "{} is working in a chat: update {} once it is done.",
                            engine.name(),
                            engine.program()
                        ),
                    );
                }
                began
            });
            // The offer goes once the new one is in its place.
            let end = Instant::now() + UPDATE;
            while began.as_ref().is_ok_and(|b| *b) && Instant::now() < end {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let now = written(&program);
                if now.is_some() && now != before {
                    let _ = cx.update(|_, cx| check_version(engine, cx));
                    return;
                }
            }
        })
        .detach();
}

pub fn problem(engine: Engine, cx: &App) -> Option<String> {
    known(engine, cx)
        .filter(|c| c.answer.is_none())
        .and_then(|c| c.error.clone())
}

pub fn loading(engine: Engine, cx: &App) -> bool {
    known(engine, cx).is_some_and(|c| c.loading)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_models_claude_code_offers() {
        let m = parse_models(&json!({ "models": [
            { "value": "default", "resolvedModel": "claude-sonnet-5-5", "displayName": "Default (recommended)", "description": "Sonnet 5.5", "supportedEffortLevels": ["low", "medium", "high"] },
            { "value": "opus" },
            { "displayName": "no value" },
        ]}));
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].resolved, "claude-sonnet-5-5");
        assert_eq!(m[0].effort_levels, ["low", "medium", "high"]);
        assert_eq!(m[1].display_name, "opus");
        assert!(m[1].effort_levels.is_empty());
    }

    #[test]
    fn knows_an_update_and_how_to_make_it() {
        assert!(is_newer("2.1.357", "2.1.289") && is_newer("2.2.0", "2.1.999"));
        assert!(!is_newer("2.1.289", "2.1.289") && !is_newer("2.1.9", "2.1.10"));
        assert!(!is_newer("next", "2.1.289") && !is_newer("2.1.357", ""));
        let command = |engine, path: &str| update_command(engine, &Launch::of(path.into()));
        let script = |path: &str| Launch {
            program: r"C:\nodejs\node.exe".into(),
            args: vec![path.into()],
        };
        let npm = r"C:\npm\node_modules\@openai\codex\vendor\x\bin\codex.exe";
        let codex = command(Engine::ChatGpt, npm);
        assert_eq!(codex.unwrap(), "npm install -g @openai/codex@latest");
        let gemini = script(r"C:\npm\node_modules\@google\gemini-cli\bundle\gemini.js");
        let gemini = update_command(Engine::Gemini, &gemini);
        assert_eq!(gemini.unwrap(), "npm install -g @google/gemini-cli@latest");
        let own = command(Engine::Claude, r"C:\O'Neil\.local\bin\claude.exe");
        assert_eq!(own.unwrap(), r"& 'C:\O''Neil\.local\bin\claude.exe' update");
        let own = command(Engine::ChatGpt, r"C:\bin\codex.exe");
        assert_eq!(own.unwrap(), r"& 'C:\bin\codex.exe' update");
        // No way to update these is known.
        assert_eq!(command(Engine::Gemini, r"C:\bin\gemini.exe"), None);
        assert_eq!(
            update_command(Engine::ChatGpt, &script(r"C:\src\codex.js")),
            None
        );
    }

    #[gpui_kit::test]
    fn the_newer_answer_has_the_models(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            for engine in Engine::ALL {
                assert!(models(engine, cx).is_empty() && update(engine, cx).is_none());
                let key = key(engine, cx);
                *caps(engine, cx) = Caps {
                    key,
                    answer: Some(json!({ "models": [{ "value": engine.id() }] })),
                    installed: Some(Installed {
                        program: PathBuf::new(),
                        version: "2.1.289".into(),
                        update: Some("update it".into()),
                    }),
                    newest: Some("2.1.357".into()),
                    ..Caps::default()
                };
                assert_eq!(models(engine, cx)[0].value, engine.id());
                let versions = ("2.1.289".to_owned(), "2.1.357".to_owned());
                assert_eq!(update(engine, cx), Some(versions));
                // Nothing is offered that Studio cannot do.
                caps(engine, cx).installed.as_mut().unwrap().update = None;
                assert_eq!(update(engine, cx), None);
            }
        });
    }
}
