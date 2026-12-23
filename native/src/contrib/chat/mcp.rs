//! MCP Servers (`web/src/contrib/mcp`, `server/src/mcp/config.ts`, `health.ts`): every server the chat can use, by
//! scope, each with a live status (checked by connecting the way a client does: initialize, then tools/list), its
//! tools, an In chat switch (chat.disabledMcpServers), and a form to register a local command or a URL. Servers
//! are Claude Code's own (~/.claude.json and the folder's .mcp.json), added and removed through `claude mcp`, so
//! the `claude` command sees them too. Code Designer's own servers (studio, those of features such as the Map Editor,
//! and the emulator's debugger) are listed first.

use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, PathPromptOptions, PromptLevel, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        input::{Input, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb,
};
use serde_json::{Value, json};

use super::{
    accounts::{button, card, muted, page},
    session::find_claude_cli,
};
use crate::{
    base::icons::{self, icon},
    platform::{ai_tools, configuration, dialogs, output},
    theme,
};

pub const MCP: &str = "workbench.mcp";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    App,
    User,
    Local,
    Project,
}

impl Scope {
    fn id(self) -> &'static str {
        match self {
            Scope::App => "app",
            Scope::User => "user",
            Scope::Local => "local",
            Scope::Project => "project",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Scope::App => "Code Designer Studio",
            Scope::User => "User",
            Scope::Local => "This folder (private)",
            Scope::Project => "This folder (shared)",
        }
    }
    fn note(self) -> &'static str {
        match self {
            Scope::App => "Added to every chat by Code Designer Studio itself.",
            Scope::User => "Your servers, in every folder (Claude Code's user scope).",
            Scope::Local => "Only in the open folder, not shared (Claude Code's local scope).",
            Scope::Project => "In the open folder's .mcp.json, shared with the repository.",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub scope: Scope,
    /// stdio, http or sse.
    pub kind: String,
    pub command: String,
    pub args: Vec<String>,
    pub env: HashMap<String, String>,
    pub url: String,
    pub description: Option<String>,
}

fn to_server(name: &str, scope: Scope, raw: &Value) -> Option<Server> {
    let strings = |v: Option<&Value>| -> Vec<String> {
        v.and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default()
    };
    let record = |v: Option<&Value>| -> HashMap<String, String> {
        v.and_then(Value::as_object)
            .map(|o| {
                o.iter()
                    .filter_map(|(k, x)| Some((k.clone(), x.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    };
    let command = raw
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let url = raw
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let kind = match raw.get("type").and_then(Value::as_str) {
        Some(t @ ("http" | "sse")) => t.to_owned(),
        _ if !url.is_empty() && command.is_empty() => "http".into(),
        _ => "stdio".into(),
    };
    if (kind == "stdio" && command.is_empty()) || (kind != "stdio" && url.is_empty()) {
        return None;
    }
    Some(Server {
        name: name.to_owned(),
        scope,
        kind,
        command,
        args: strings(raw.get("args")),
        env: record(raw.get("env")),
        url,
        description: None,
    })
}

fn same_path(a: &str, b: &Path) -> bool {
    let norm = |p: &str| p.replace('\\', "/").trim_end_matches('/').to_lowercase();
    norm(a) == norm(&b.to_string_lossy())
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Claude Code's servers for a folder (or just the user's, without one).
pub fn configured(cwd: Option<&Path>) -> Vec<Server> {
    let mut out = Vec::new();
    let claude_json: Value = std::fs::read_to_string(home().join(".claude.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let push = |out: &mut Vec<Server>, scope: Scope, servers: Option<&Value>| {
        if let Some(o) = servers.and_then(Value::as_object) {
            out.extend(
                o.iter()
                    .filter_map(|(name, raw)| to_server(name, scope, raw)),
            );
        }
    };
    push(&mut out, Scope::User, claude_json.get("mcpServers"));
    if let Some(cwd) = cwd {
        let project = claude_json
            .get("projects")
            .and_then(Value::as_object)
            .and_then(|p| p.iter().find(|(path, _)| same_path(path, cwd)).map(|x| x.1));
        push(
            &mut out,
            Scope::Local,
            project.and_then(|p| p.get("mcpServers")),
        );
        let mcp_json: Value = std::fs::read_to_string(cwd.join(".mcp.json"))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        push(&mut out, Scope::Project, mcp_json.get("mcpServers"));
    }
    out
}

pub fn valid_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// Splits a command line into arguments, keeping quoted parts together (backslashes are path separators).
pub fn split_args(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut arg = String::new();
        if c == '"' || c == '\'' {
            chars.next();
            while let Some(ch) = chars.next() {
                if ch == '\\' && c == '"' && chars.peek() == Some(&'"') {
                    arg.push('"');
                    chars.next();
                } else if ch == c {
                    break;
                } else {
                    arg.push(ch);
                }
            }
        } else {
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() {
                    break;
                }
                arg.push(ch);
                chars.next();
            }
        }
        out.push(arg);
    }
    out
}

/// `KEY=value` (or `Key: value`) lines as pairs; lines without the separator are skipped.
pub fn parse_pairs(text: &str, separator: char) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let at = l.find(separator).filter(|at| *at > 0)?;
            Some((l[..at].trim().to_owned(), l[at + 1..].trim().to_owned()))
        })
        .collect()
}

fn hidden(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

/// Runs `claude mcp …` (which owns Claude Code's files); its error's last lines on failure.
fn claude_mcp(args: &[String], cwd: Option<&Path>, explicit: Option<&Path>) -> Result<(), String> {
    let path = find_claude_cli(explicit).ok_or("Claude Code is not installed.")?;
    let out = hidden(
        Command::new(path)
            .args(args)
            .current_dir(cwd.map(Path::to_path_buf).unwrap_or_else(home)),
    )
    .output()
    .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stderr),
            String::from_utf8_lossy(&out.stdout)
        );
        Err(text
            .trim()
            .lines()
            .rev()
            .take(2)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" "))
    }
}

/// The JSON `claude mcp add-json` takes.
pub fn add_json(s: &Server) -> String {
    if s.kind == "stdio" {
        json!({ "type": "stdio", "command": s.command, "args": s.args, "env": s.env }).to_string()
    } else {
        json!({ "type": s.kind, "url": s.url, "headers": s.env }).to_string()
    }
}

fn add_server(s: &Server, cwd: Option<&Path>, explicit: Option<&Path>) -> Result<(), String> {
    let args = vec![
        "mcp".into(),
        "add-json".into(),
        "--scope".into(),
        s.scope.id().into(),
        s.name.clone(),
        add_json(s),
    ];
    claude_mcp(
        &args,
        if s.scope == Scope::User { None } else { cwd },
        explicit,
    )
}

fn remove_server(s: &Server, cwd: Option<&Path>, explicit: Option<&Path>) -> Result<(), String> {
    let args = vec![
        "mcp".into(),
        "remove".into(),
        "--scope".into(),
        s.scope.id().into(),
        s.name.clone(),
    ];
    claude_mcp(
        &args,
        if s.scope == Scope::User { None } else { cwd },
        explicit,
    )
}

// ── Health ──────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Health {
    /// connected, failed or needs-auth.
    pub status: String,
    pub server_name: Option<String>,
    pub server_version: Option<String>,
    pub tools: Vec<(String, String)>,
    pub error: Option<String>,
    pub ms: u128,
}

const TIMEOUT: Duration = Duration::from_secs(20);

/// A command as Windows starts it without a shell: `npx` is the npx.cmd on PATH, run through cmd.exe.
fn resolve_command(command: &str, args: &[String]) -> (PathBuf, Vec<String>) {
    let mut file = PathBuf::from(command);
    if (file.extension().is_none() || !file.exists())
        && let Some(path) = std::env::var_os("PATH")
    {
        'search: for dir in std::env::split_paths(&path) {
            for ext in ["exe", "cmd", "bat"] {
                let candidate = dir.join(format!("{command}.{ext}"));
                if candidate.exists() {
                    file = candidate;
                    break 'search;
                }
            }
        }
    }
    let is_batch = file
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if is_batch {
        let mut all = vec!["/d".into(), "/c".into(), file.display().to_string()];
        all.extend(args.iter().cloned());
        return (
            std::env::var_os("ComSpec")
                .map(PathBuf::from)
                .unwrap_or_else(|| "cmd.exe".into()),
            all,
        );
    }
    (file, args.to_vec())
}

fn tools_of(result: &Value) -> Vec<(String, String)> {
    result
        .get("tools")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|t| {
                    (
                        t.get("name")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                        t.get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Starts a stdio server, asks it initialize and tools/list, and stops it.
pub fn check_stdio(command: &str, args: &[String], env: &HashMap<String, String>) -> Health {
    let started = Instant::now();
    let failed = |error: String| Health {
        status: "failed".into(),
        error: Some(error),
        ms: started.elapsed().as_millis(),
        ..Default::default()
    };
    let (file, args) = resolve_command(command, args);
    let mut child = match hidden(
        Command::new(&file)
            .args(&args)
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null()),
    )
    .spawn()
    {
        Ok(c) => c,
        Err(e) => return failed(format!("It could not start: {e}")),
    };
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return failed("It could not start: no pipes.".into());
    };
    let (tx, rx) = mpsc::channel::<Value>();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Ok(v) = serde_json::from_str::<Value>(line.trim())
                && tx.send(v).is_err()
            {
                break;
            }
        }
    });
    let send = |stdin: &mut std::process::ChildStdin, v: Value| {
        let _ = writeln!(stdin, "{v}");
        let _ = stdin.flush();
    };
    send(
        &mut stdin,
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "code-designer", "version": env!("CARGO_PKG_VERSION") } } }),
    );
    let mut health = Health::default();
    let result = loop {
        let left = TIMEOUT.saturating_sub(started.elapsed());
        match rx.recv_timeout(left) {
            Ok(m) if m.get("id") == Some(&json!(1)) => {
                if let Some(e) = m.get("error") {
                    break Err(e
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("It refused initialize.")
                        .to_owned());
                }
                let info = m.pointer("/result/serverInfo");
                health.server_name = info
                    .and_then(|i| i.get("name"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                health.server_version = info
                    .and_then(|i| i.get("version"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                send(
                    &mut stdin,
                    json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
                );
                send(
                    &mut stdin,
                    json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
                );
            }
            Ok(m) if m.get("id") == Some(&json!(2)) => {
                break Ok(tools_of(m.get("result").unwrap_or(&Value::Null)));
            }
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {
                break Err(format!("No answer within {} seconds.", TIMEOUT.as_secs()));
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                let code = child
                    .wait()
                    .ok()
                    .and_then(|s| s.code())
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "?".into());
                break Err(format!("It exited (code {code})."));
            }
        }
    };
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    match result {
        Ok(tools) => Health {
            status: "connected".into(),
            tools,
            ms: started.elapsed().as_millis(),
            ..health
        },
        Err(e) => failed(e),
    }
}

/// An HTTP server's status, as `claude mcp get` reports it (it signs in and speaks the transport).
fn check_remote(s: &Server, cwd: Option<&Path>, explicit: Option<&Path>) -> Health {
    let started = Instant::now();
    let Some(path) = find_claude_cli(explicit) else {
        return Health {
            status: "failed".into(),
            error: Some("Claude Code is not installed.".into()),
            ..Default::default()
        };
    };
    let out = hidden(
        Command::new(path)
            .args(["mcp", "get", &s.name])
            .current_dir(cwd.map(Path::to_path_buf).unwrap_or_else(home)),
    )
    .output();
    let text = out
        .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default();
    let status_line = text
        .lines()
        .find(|l| l.trim_start().to_lowercase().starts_with("status"))
        .unwrap_or_default()
        .to_lowercase();
    let status = if status_line.contains("connected") && !status_line.contains("fail") {
        "connected"
    } else if status_line.contains("auth") {
        "needs-auth"
    } else {
        "failed"
    };
    Health {
        status: status.into(),
        error: (status == "failed")
            .then(|| status_line.trim().to_owned())
            .filter(|e| !e.is_empty()),
        ms: started.elapsed().as_millis(),
        ..Default::default()
    }
}

// ── The screen ──────────────────────────────────────────────────────────────

/// The add form's choices (its text fields are inputs).
struct Form {
    scope: Scope,
    http: bool,
    problem: Option<String>,
    busy: bool,
}

pub struct McpEditor {
    focus: FocusHandle,
    servers: Vec<Server>,
    health: HashMap<String, Option<Health>>,
    open: HashSet<String>,
    form: Option<Form>,
    name: Entity<InputState>,
    command: Entity<InputState>,
    args: Entity<InputState>,
    env: Entity<InputState>,
    url: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

fn key(s: &Server) -> String {
    format!("{}:{}", s.scope.id(), s.name)
}

impl McpEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let mut editor = Self {
            focus: cx.focus_handle(),
            servers: Vec::new(),
            health: HashMap::new(),
            open: HashSet::new(),
            form: None,
            name: input("my-server", window, cx),
            command: input("C:\\Tools\\server.exe or npx", window, cx),
            args: input("mcp --root \"C:\\My Folder\"", window, cx),
            env: input(
                "KEY=value; KEY2=value (or Authorization: Bearer … for a URL)",
                window,
                cx,
            ),
            url: input("https://example.com/mcp", window, cx),
            _subscriptions: Vec::new(),
        };
        editor.load(cx);
        editor
    }

    fn explicit(cx: &App) -> Option<PathBuf> {
        let path = configuration::get_string(cx, "chat.claude.path").to_string();
        (!path.is_empty()).then(|| PathBuf::from(path))
    }

    /// Code Designer's own servers: studio, the features', and the emulator's debugger while its path is set.
    fn builtin(cx: &App) -> Vec<Server> {
        let mut out = Vec::new();
        let token = super::ui_control::server(cx).map(|s| s.token.clone());
        let studio = (
            ai_tools::STUDIO,
            "Code Designer Studio itself: the AI reads the screen, clicks, types, runs commands and opens editors, and works with \
             the emulator's memory cards, hard disk and accessories.",
        );
        let features = ai_tools::servers(cx);
        for (name, description) in
            std::iter::once(studio).chain(features.iter().map(|s| (s.id, s.description)))
        {
            let Some((command, args)) = super::ui_control::mcp_command(cx, name) else {
                continue;
            };
            out.push(Server {
                name: name.into(),
                scope: Scope::App,
                kind: "stdio".into(),
                command,
                args,
                env: token
                    .iter()
                    .map(|t| (super::ui_control::TOKEN_ENV.into(), t.clone()))
                    .collect(),
                url: String::new(),
                description: Some(description.into()),
            });
        }
        for (name, command, args, description) in crate::contrib::console::emulator_mcp_servers(cx)
        {
            out.push(Server {
                name,
                scope: Scope::App,
                kind: "stdio".into(),
                command,
                args,
                env: HashMap::new(),
                url: String::new(),
                description: Some(description),
            });
        }
        out
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let folder = crate::contrib::files::folder(cx);
        let mut all = Self::builtin(cx);
        all.extend(configured(folder.as_deref()));
        self.servers = all;
        self.health.clear();
        let list = self.servers.clone();
        for s in list {
            self.check(s, cx);
        }
        cx.notify();
    }

    fn check(&mut self, s: Server, cx: &mut Context<Self>) {
        let k = key(&s);
        self.health.insert(k.clone(), None);
        let folder = crate::contrib::files::folder(cx);
        let explicit = Self::explicit(cx);
        let task = cx.background_executor().spawn(async move {
            if s.kind == "stdio" {
                check_stdio(&s.command, &s.args, &s.env)
            } else {
                check_remote(&s, folder.as_deref(), explicit.as_deref())
            }
        });
        cx.spawn(async move |this, cx| {
            let health = task.await;
            let _ = this.update(cx, |this, cx| {
                this.health.insert(k, Some(health));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for input in [&self.name, &self.command, &self.args, &self.env, &self.url] {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.name.update(cx, |s, cx| s.focus(window, cx));
        self.form = Some(Form {
            scope: Scope::User,
            http: false,
            problem: None,
            busy: false,
        });
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.form else { return };
        let text = |e: &Entity<InputState>, cx: &App| e.read(cx).value().trim().to_string();
        let name = text(&self.name, cx);
        let env_text = text(&self.env, cx).replace(';', "\n");
        let server = Server {
            name: name.clone(),
            scope: form.scope,
            kind: if form.http {
                "http".into()
            } else {
                "stdio".into()
            },
            command: text(&self.command, cx),
            args: split_args(&text(&self.args, cx)),
            env: parse_pairs(&env_text, if form.http { ':' } else { '=' }),
            url: text(&self.url, cx),
            description: None,
        };
        let problem = if !valid_name(&name) {
            Some("A name is letters, digits, - and _ (up to 64).")
        } else if !form.http && server.command.is_empty() {
            Some("A command is needed.")
        } else if form.http
            && !(server.url.starts_with("http://") || server.url.starts_with("https://"))
        {
            Some("The URL must be http or https.")
        } else {
            None
        };
        if let Some(p) = problem {
            form.problem = Some(p.into());
            cx.notify();
            return;
        }
        form.busy = true;
        let folder = crate::contrib::files::folder(cx);
        let explicit = Self::explicit(cx);
        let task = cx
            .background_executor()
            .spawn(async move { add_server(&server, folder.as_deref(), explicit.as_deref()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    output::log(cx, format!("{name} was added. New chats can use it."));
                    this.form = None;
                    this.load(cx);
                }
                Err(e) => {
                    if let Some(f) = &mut this.form {
                        f.busy = false;
                        f.problem = Some(format!("The server could not be added: {e}"));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn remove(&mut self, s: Server, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Remove the MCP server '{}'?", s.name),
            Some("Claude Code stops using it."),
            &["Remove", "Cancel"],
        );
        let folder = crate::contrib::files::folder(cx);
        let explicit = Self::explicit(cx);
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let name = s.name.clone();
            let result = cx
                .background_executor()
                .spawn(async move { remove_server(&s, folder.as_deref(), explicit.as_deref()) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = result {
                    output::log(cx, format!("[error] Could not remove {name}: {e}"));
                }
                this.load(cx);
            });
        })
        .detach();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Select the server program".into()),
            },
        );
        let command = self.command.clone();
        cx.spawn_in(window, async move |_, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = cx.update(|window, cx| {
                command.update(cx, |s, cx| {
                    s.set_value(path.display().to_string(), window, cx)
                })
            });
        })
        .detach();
    }
}

impl Focusable for McpEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn disabled(cx: &App) -> Vec<String> {
    configuration::get(cx, "chat.disabledMcpServers")
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

fn set_in_chat(cx: &mut App, name: &str, on: bool) {
    let mut off: Vec<String> = disabled(cx).into_iter().filter(|n| n != name).collect();
    if !on {
        off.push(name.to_owned());
    }
    configuration::update(cx, "chat.disabledMcpServers", json!(off));
}

fn status_dot(health: Option<&Health>) -> AnyElement {
    let (label, colour) = match health.map(|h| h.status.as_str()) {
        None => ("Checking", theme::description_foreground()),
        Some("connected") => ("Connected", rgb(0x89d185)),
        Some("needs-auth") => ("Needs sign-in", rgb(0xcca700)),
        Some(_) => ("Failed", rgb(0xf48771)),
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .text_size(px(12.))
        .text_color(colour)
        .child(div().size(px(8.)).rounded_full().bg(colour))
        .child(label)
        .into_any_element()
}

impl McpEditor {
    fn row(&self, s: &Server, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let k = key(s);
        let health = self.health.get(&k).cloned().flatten();
        let open = self.open.contains(&k);
        let in_chat = !disabled(cx).contains(&s.name);
        let target = if s.kind == "stdio" {
            std::iter::once(s.command.clone())
                .chain(s.args.iter().cloned())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            s.url.clone()
        };
        let (k_open, s_check, s_remove, name) = (k.clone(), s.clone(), s.clone(), s.name.clone());
        let has_tools = health.as_ref().is_some_and(|h| !h.tools.is_empty());
        div()
            .border_t_1()
            .border_color(theme::widget_border())
            .pt(px(8.))
            .when(!in_chat, |d| d.opacity(0.6))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        crate::workbench::parts::action_button(SharedString::from(format!("mcp-open-{ix}")), if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT })
                            .when(!has_tools, |d| d.opacity(0.4))
                            .when(has_tools, |d| {
                                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    if !this.open.remove(&k_open) {
                                        this.open.insert(k_open.clone());
                                    }
                                    cx.notify();
                                }))
                            }),
                    )
                    .child(div().pt(px(3.)).child(icon(if s.kind == "stdio" { icons::TERMINAL } else { icons::GLOBE }, px(16.)).text_color(theme::foreground())))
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
                                    .flex_wrap()
                                    .gap(px(4.))
                                    .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(s.name.clone()))
                                    .when_some(health.as_ref().and_then(|h| h.server_name.clone()), |d, n| {
                                        d.child(muted(format!("{n} {}", health.as_ref().and_then(|h| h.server_version.clone()).unwrap_or_default())))
                                    })
                                    .when(health.as_ref().is_some_and(|h| h.status == "connected"), |d| {
                                        let h = health.as_ref().unwrap();
                                        d.child(muted(format!("· {} tool{} · {} ms", h.tools.len(), if h.tools.len() == 1 { "" } else { "s" }, h.ms)))
                                    }),
                            )
                            .when_some(s.description.clone(), |d, t| d.child(div().text_size(px(12.)).child(t)))
                            .child(div().text_size(px(12.)).font_family(theme::MONO_FONT).text_color(theme::description_foreground()).overflow_hidden().whitespace_nowrap().child(target))
                            .when_some(health.as_ref().and_then(|h| h.error.clone()), |d, e| d.child(div().text_size(px(12.)).text_color(rgb(0xf48771)).child(e)))
                            .when(!s.env.is_empty() && s.scope != Scope::App, |d| d.child(muted(format!("env: {}", s.env.keys().cloned().collect::<Vec<_>>().join(", "))).text_size(px(12.)))),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("mcp-inchat-{ix}")))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .child(
                                div()
                                    .size(px(14.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(3.))
                                    .bg(theme::input_bg())
                                    .border_1()
                                    .border_color(theme::input_border())
                                    .when(in_chat, |d| d.child(icon(icons::CHECK, px(12.)).text_color(theme::foreground()))),
                            )
                            .child("In chat")
                            .tooltip(move |w, cx| {
                                Tooltip::new(if in_chat { "Its tools go to new chats. Clear to keep them out and save tokens." } else { "Kept out of new chats. Check to give them its tools." }).build(w, cx)
                            })
                            .on_click(move |_, _, cx| set_in_chat(cx, &name, !in_chat)),
                    )
                    .child(status_dot(health.as_ref()))
                    .child(
                        crate::workbench::parts::action_button(SharedString::from(format!("mcp-check-{ix}")), icons::REFRESH)
                            .tooltip(|w, cx| Tooltip::new("Check Again").build(w, cx))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.check(s_check.clone(), cx))),
                    )
                    .when(s.scope != Scope::App, |d| {
                        d.child(
                            crate::workbench::parts::action_button(SharedString::from(format!("mcp-remove-{ix}")), icons::TRASH)
                                .tooltip(|w, cx| Tooltip::new("Remove").build(w, cx))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.remove(s_remove.clone(), window, cx))),
                        )
                    }),
            )
            .when(open, |d| {
                d.child(
                    div()
                        .pl(px(56.))
                        .pt(px(4.))
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .children(health.iter().flat_map(|h| h.tools.clone()).map(|(name, description)| {
                            div()
                                .flex()
                                .gap(px(8.))
                                .text_size(px(12.))
                                .child(div().flex_none().font_family(theme::MONO_FONT).child(name))
                                .child(muted(description.lines().next().unwrap_or_default().to_owned()).overflow_hidden().whitespace_nowrap())
                        })),
                )
            })
            .into_any_element()
    }

    fn render_form(&self, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let folder = crate::contrib::files::folder(cx).is_some();
        let label = |t: &'static str| {
            div()
                .w(px(100.))
                .flex_none()
                .text_color(theme::description_foreground())
                .child(t)
        };
        let field = |t: &'static str, input: &Entity<InputState>| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(label(t))
                .child(div().flex_1().child(Input::new(input)))
        };
        let weak = cx.entity().downgrade();
        let (weak_scope, weak_kind) = (weak.clone(), weak.clone());
        let scope = form.scope;
        let http = form.http;
        let scope_label = match scope {
            Scope::User => "User: every folder",
            Scope::Local => "This folder, private",
            Scope::Project => "This folder, shared (.mcp.json)",
            Scope::App => "",
        };
        let drop = |id: &'static str, text: &'static str| {
            use gpui_kit::component::Sizable;
            gpui_kit::component::button::Button::new(id)
                .label(text)
                .dropdown_caret(true)
                .xsmall()
        };
        card(icons::ADD, "Add an MCP server")
            .child(field("Name", &self.name))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(label("Scope"))
                    .child(
                        drop("mcp-scope", scope_label).dropdown_menu(move |mut menu, _, _| {
                            for (s, t, enabled) in [
                                (Scope::User, "User: every folder", true),
                                (Scope::Local, "This folder, private", folder),
                                (Scope::Project, "This folder, shared (.mcp.json)", folder),
                            ] {
                                let weak = weak_scope.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(t)
                                        .checked(s == scope)
                                        .disabled(!enabled)
                                        .on_click(move |_, _, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                if let Some(f) = &mut this.form {
                                                    f.scope = s;
                                                }
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(label("Transport"))
                    .child(
                        drop(
                            "mcp-kind",
                            if http {
                                "URL (HTTP)"
                            } else {
                                "Local command (stdio)"
                            },
                        )
                        .dropdown_menu(move |mut menu, _, _| {
                            for (h, t) in [(false, "Local command (stdio)"), (true, "URL (HTTP)")] {
                                let weak = weak_kind.clone();
                                menu =
                                    menu.item(PopupMenuItem::new(t).checked(h == http).on_click(
                                        move |_, _, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                if let Some(f) = &mut this.form {
                                                    f.http = h;
                                                }
                                                cx.notify();
                                            });
                                        },
                                    ));
                            }
                            menu
                        }),
                    ),
            )
            .when(!http, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(label("Command"))
                        .child(div().flex_1().child(Input::new(&self.command)))
                        .child(button("mcp-browse", "Browse…", false).on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.browse(window, cx)),
                        )),
                )
                .child(field("Arguments", &self.args))
                .child(field("Environment", &self.env))
            })
            .when(http, |d| {
                d.child(field("URL", &self.url))
                    .child(field("Headers", &self.env))
            })
            .when_some(form.problem.clone(), |d, p| {
                d.child(div().text_color(rgb(0xf48771)).child(p))
            })
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        button(
                            "mcp-add-submit",
                            if form.busy { "Adding…" } else { "Add Server" },
                            true,
                        )
                        .when(!form.busy, |d| {
                            d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit(cx)))
                        }),
                    )
                    .child(
                        button("mcp-add-cancel", "Cancel", false).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.form = None;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .into_any_element()
    }
}

impl Render for McpEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let folder = crate::contrib::files::folder(cx).is_some();
        let mut body = div()
            .max_w(px(860.))
            .mx_auto()
            .px(px(32.))
            .pb(px(48.))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .mb(px(16.))
                    .child(
                        button("mcp-check-all", "Check All", false).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                let list = this.servers.clone();
                                for s in list {
                                    this.check(s, cx);
                                }
                            },
                        )),
                    )
                    .child(button("mcp-add", "Add Server", true).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.open_form(window, cx)),
                    )),
            );
        if let Some(form) = &self.form {
            let el = self.render_form(form, cx);
            body = body.child(el);
        }
        let mut ix = 0;
        for scope in [Scope::App, Scope::User, Scope::Local, Scope::Project] {
            let list: Vec<Server> = self
                .servers
                .iter()
                .filter(|s| s.scope == scope)
                .cloned()
                .collect();
            if list.is_empty()
                && (scope == Scope::App
                    || (matches!(scope, Scope::Local | Scope::Project) && !folder))
            {
                continue;
            }
            let mut c = div()
                .border_1()
                .border_color(theme::widget_border())
                .rounded(px(8.))
                .px(px(18.))
                .py(px(14.))
                .mb(px(16.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.))
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(scope.title()),
                        )
                        .child(muted(scope.note()).text_size(px(12.))),
                );
            if list.is_empty() {
                c = c.child(muted("None."));
            }
            for s in &list {
                c = c.child(self.row(s, ix, cx));
                ix += 1;
            }
            body = body.child(c);
        }
        body = body.child(muted(
            "An emulator's debugger tools appear here once its path is set (Ps2Emulator: Path in Settings). Clear In chat on any server to keep its tools out of new chats.",
        ));
        page(
            "mcp",
            "MCP Servers",
            "Tools the chat can use, as each server reports them. Servers under User and This folder are Claude Code's, so the claude command uses them too.",
        )
        .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_command_lines_and_pairs_as_the_web_build() {
        assert_eq!(
            split_args(r#"mcp --root "C:\My Folder" 'x y'"#),
            ["mcp", "--root", r"C:\My Folder", "x y"]
        );
        assert_eq!(
            parse_pairs("A=1\nbad\nB = two", '='),
            HashMap::from([("A".into(), "1".into()), ("B".into(), "two".into())])
        );
        assert!(valid_name("my-server_2") && !valid_name("bad name"));
        let raw = json!({"command": "npx", "args": ["-y", "pkg"], "env": {"K": "v"}});
        let s = to_server("x", Scope::User, &raw).unwrap();
        assert_eq!((s.kind.as_str(), s.args.len()), ("stdio", 2));
        assert!(
            to_server("y", Scope::User, &json!({"url": "https://a/mcp"}))
                .is_some_and(|s| s.kind == "http")
        );
        assert!(add_json(&s).contains("\"type\":\"stdio\""));
    }
}
