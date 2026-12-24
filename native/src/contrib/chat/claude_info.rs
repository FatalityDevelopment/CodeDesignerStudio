//! What Claude Code, Codex or Gemini CLI offers for the open folder and account (`server/src/chat/capabilities.ts`,
//! `web/src/contrib/chat/claudeInfo.ts`): its models, each with the exact model it runs and the effort levels it
//! takes, its agents and its commands (skills). Claude Code reports these in its answer to the control channel's
//! `initialize` request, so this starts it briefly, asks, and stops it; asked again when the account, Claude Code's
//! path or the folder changes, and after a few minutes. Codex and Gemini CLI are asked for their models the same way.

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use gpui_kit::{App, Global};
use serde_json::{Value, json};

use super::{
    accounts::Auth,
    codex,
    engine::{self, Engine, Launch},
    gemini,
    session::{find_claude_cli, home},
};
use crate::platform::configuration;

const TTL: Duration = Duration::from_secs(5 * 60);
const RETRY: Duration = Duration::from_secs(5);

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
    let fresh = caps.key == key
        && caps.at.is_some_and(|at| {
            // Gemini CLI takes a while to say that it has no sign-in: not asked as often.
            let retry = if engine == Engine::Claude {
                RETRY
            } else {
                RETRY * 6
            };
            at.elapsed() < if caps.answer.is_some() { TTL } else { retry }
        });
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

fn prepare(engine: Engine, cx: &App) -> Result<Probe, String> {
    let path = configuration::get_string(cx, engine.path_key()).to_string();
    let path = (!path.is_empty()).then(|| PathBuf::from(&path));
    let missing = || format!("{} is not installed.", engine.program());
    Ok(match engine {
        Engine::Claude => {
            let path = find_claude_cli(path.as_deref()).ok_or_else(missing)?;
            let auth = super::accounts::chat_auth(cx)?;
            Box::new(move |cwd| probe(path, cwd, auth))
        }
        Engine::ChatGpt => {
            let launch = engine::find(engine, path.as_deref()).ok_or_else(missing)?;
            Box::new(move |cwd| probe_codex(launch, cwd))
        }
        Engine::Gemini => {
            let launch = engine::find(engine, path.as_deref()).ok_or_else(missing)?;
            let key = super::accounts::gemini_key()?;
            Box::new(move |cwd| probe_gemini(launch, cwd, key))
        }
    })
}

fn load(engine: Engine, cx: &mut App, key: String) {
    let probe = match prepare(engine, cx) {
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
    }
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

pub fn models(engine: Engine, cx: &App) -> Vec<Model> {
    answer(engine, cx)
        .map(|a| parse_models(&a))
        .unwrap_or_default()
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
}
