//! What Claude Code offers for the open folder and account (`server/src/chat/capabilities.ts`,
//! `web/src/contrib/chat/claudeInfo.ts`): its models, each with the exact model it runs and the effort levels it
//! takes, its agents and its commands (skills). Claude Code reports these in its answer to the control channel's
//! `initialize` request, so this starts it briefly, asks, and stops it; asked again when the account, Claude Code's
//! path or the folder changes, and after a few minutes.

use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use gpui_kit::{App, Global};
use serde_json::{Value, json};

use super::{accounts::Auth, session::find_claude_cli};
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
struct Caps {
    /// What the answer depends on: Claude Code's path, the folder and the account.
    key: String,
    answer: Option<Value>,
    error: Option<String>,
    loading: bool,
    at: Option<Instant>,
}

impl Global for Caps {}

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

fn key(cx: &App) -> String {
    format!(
        "{}|{}|{}",
        configuration::get_string(cx, "chat.claude.path"),
        crate::contrib::files::folder(cx)
            .map(|p| p.display().to_string().to_lowercase())
            .unwrap_or_default(),
        configuration::get_string(cx, "chat.claude.account"),
    )
}

/// Asks Claude Code when there is no answer for the account and folder yet, or it is old (views call this).
pub fn ensure(cx: &mut App) {
    let key = key(cx);
    let caps = cx.default_global::<Caps>();
    let fresh = caps.key == key
        && caps
            .at
            .is_some_and(|at| at.elapsed() < if caps.answer.is_some() { TTL } else { RETRY });
    if caps.loading || fresh {
        return;
    }
    load(cx, key);
}

/// Asks again now (Agents & Skills' Refresh).
pub fn reload(cx: &mut App) {
    let key = key(cx);
    load(cx, key);
}

fn load(cx: &mut App, key: String) {
    let path = configuration::get_string(cx, "chat.claude.path").to_string();
    let Some(path) = find_claude_cli((!path.is_empty()).then(|| PathBuf::from(&path)).as_deref())
    else {
        let caps = cx.default_global::<Caps>();
        caps.key = key;
        caps.error = Some("Claude Code is not installed.".into());
        caps.at = Some(Instant::now());
        return;
    };
    let auth = match super::accounts::chat_auth(cx) {
        Ok(a) => a,
        Err(e) => {
            let caps = cx.default_global::<Caps>();
            caps.key = key;
            caps.error = Some(e);
            caps.at = Some(Instant::now());
            return;
        }
    };
    let cwd = crate::contrib::files::folder(cx)
        .filter(|p| p.is_dir())
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    {
        let caps = cx.default_global::<Caps>();
        // Another account's or folder's answer is not this one's.
        if caps.key != key {
            caps.answer = None;
        }
        caps.key = key.clone();
        caps.loading = true;
    }
    let task = cx
        .background_executor()
        .spawn(async move { probe(path, cwd, auth) });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let caps = cx.default_global::<Caps>();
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

/// Claude Code's answer for this account and folder: the running chat's own when it has one, else the probe's.
pub fn answer(cx: &App) -> Option<Value> {
    let caps = cx.try_global::<Caps>();
    let probed = caps
        .filter(|c| c.key == key(cx))
        .and_then(|c| c.answer.clone());
    super::session_capabilities(cx).or(probed)
}

pub fn models(cx: &App) -> Vec<Model> {
    answer(cx).map(|a| parse_models(&a)).unwrap_or_default()
}

pub fn problem(cx: &App) -> Option<String> {
    cx.try_global::<Caps>()
        .filter(|c| c.answer.is_none())
        .and_then(|c| c.error.clone())
}

pub fn loading(cx: &App) -> bool {
    cx.try_global::<Caps>().is_some_and(|c| c.loading)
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
