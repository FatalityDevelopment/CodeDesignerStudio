//! A chat session (`server/src/chat/session.ts`, without the server): one Claude Code process in stream-json mode,
//! launched with the user's own Claude Code login. Messages go in on its stdin; its output becomes transcript items;
//! approvals it asks for over its control channel are shown in the chat and answered from there. Chats are saved
//! where the web build saves them (`%APPDATA%\CodeDesignerStudio\chats`), so they come back after a restart, open in
//! either build, and continue with --resume.

use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

use futures::{
    StreamExt,
    channel::{mpsc, oneshot},
};
use gpui_kit::{App, AsyncApp, Context, EventEmitter, Task, WeakEntity};
use serde_json::{Value, json};

use super::transcript::{Answer, ChatItem, ToolStatus, Transcript};

/// What a message is sent with: the chat's settings when it was sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub cwd: Option<PathBuf>,
    /// A model alias or name; "default" leaves it to Claude Code.
    pub model: String,
    pub effort: String,
    /// "ask" asks before edits and commands; the others are Claude Code's permission modes.
    pub permission_mode: String,
    pub claude_path: Option<PathBuf>,
    /// The MCP servers Code Designer adds itself (the studio server), as Claude Code's --mcp-config takes them.
    pub mcp_config: Option<String>,
    /// Tools Claude may not use (servers switched off: mcp__<name>).
    pub disallowed: Vec<String>,
    /// Tools Claude may use without asking (Studio's tools that only look).
    pub allowed: Vec<String>,
    /// How Claude Code signs in (Accounts): an error says why it cannot.
    pub auth: Result<super::accounts::Auth, String>,
    /// The account the conversation belongs to (chat.claude.account), saved with the chat.
    pub account: String,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            cwd: None,
            model: String::new(),
            effort: String::new(),
            permission_mode: String::new(),
            claude_path: None,
            mcp_config: None,
            disallowed: Vec::new(),
            allowed: Vec::new(),
            auth: Ok(super::accounts::Auth::Subscription(None)),
            account: "subscription".into(),
        }
    }
}

/// The command-line arguments for a chat's Claude Code process.
pub fn claude_args(options: &Options, resume: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = [
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--include-partial-messages",
        // Approvals come to us over the control channel.
        "--permission-prompt-tool",
        "stdio",
        // Hooks the user configured show in the chat as they run.
        "--include-hook-events",
    ]
    .map(str::to_owned)
    .into();
    if options.permission_mode != "ask" && !options.permission_mode.is_empty() {
        args.extend(["--permission-mode".into(), options.permission_mode.clone()]);
    }
    if !options.model.is_empty() && options.model != "default" {
        args.extend(["--model".into(), options.model.clone()]);
    }
    if !options.effort.is_empty() && options.effort != "default" {
        args.extend(["--effort".into(), options.effort.clone()]);
    }
    if !options.disallowed.is_empty() {
        args.push("--disallowedTools".into());
        args.extend(options.disallowed.iter().cloned());
    }
    if !options.allowed.is_empty() {
        args.push("--allowedTools".into());
        args.extend(options.allowed.iter().cloned());
    }
    if let Some(config) = &options.mcp_config {
        args.extend(["--mcp-config".into(), config.clone()]);
    }
    if let Some(id) = resume {
        args.extend(["--resume".into(), id.to_owned()]);
    }
    args
}

/// Cuts a text to about its last `max` bytes, between two characters.
fn keep_end(text: &mut String, max: usize) {
    if text.len() > max {
        let from = text.ceil_char_boundary(text.len() - max);
        text.drain(..from);
    }
}

/// What an "Always allow" covers: a shell command exactly, any other tool by name.
pub fn permission_key(tool: &str, input: &Value) -> String {
    match input.get("command").and_then(Value::as_str) {
        Some(command) if tool == "Bash" || tool == "PowerShell" => format!("{tool}:{command}"),
        _ => tool.to_owned(),
    }
}

/// Where `claude` lives: an explicit path, then PATH, then the npm and native installers' locations.
pub fn find_claude_cli(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        return p.exists().then(|| p.to_owned());
    }
    let mut candidates = Vec::new();
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            candidates.push(dir.join("claude.exe"));
            // npm's shim folder: the real executable is in the package beside it.
            candidates.push(
                dir.join("node_modules")
                    .join("@anthropic-ai")
                    .join("claude-code")
                    .join("bin")
                    .join("claude.exe"),
            );
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        candidates.push(
            PathBuf::from(appdata)
                .join("npm/node_modules/@anthropic-ai/claude-code/bin/claude.exe"),
        );
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        candidates.push(
            PathBuf::from(home)
                .join(".local")
                .join("bin")
                .join("claude.exe"),
        );
    }
    candidates.into_iter().find(|c| c.exists())
}

pub fn chats_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("CodeDesignerStudio")
        .join("chats")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// A new chat's id (lower-case letters, digits and dashes, as the web build's).
pub fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!(
        "{:x}-{:x}",
        nanos / 1_000_000,
        (nanos % 1_000_000) ^ std::process::id() as u128
    )
}

pub fn is_chat_id(id: &str) -> bool {
    (8..=64).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// A saved chat's title and when it last changed, for the chats list.
pub struct Summary {
    pub id: String,
    pub title: String,
    pub updated: u64,
}

/// Saved chats, newest first.
pub fn list_chats() -> Vec<Summary> {
    let mut out: Vec<Summary> = std::fs::read_dir(chats_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
            Some(Summary {
                id: v.get("id")?.as_str()?.to_owned(),
                title: v
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("Chat")
                    .to_owned(),
                updated: v.get("updated").and_then(Value::as_u64).unwrap_or(0),
            })
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.updated));
    out
}

enum Line {
    Out(Value),
    Exit(Option<i32>),
}

struct Process {
    child: Child,
    stdin: ChildStdin,
    fingerprint: Options,
    _reader: Task<()>,
}

pub struct ChatSession {
    pub id: String,
    pub title: String,
    created: u64,
    updated: u64,
    pub transcript: Transcript,
    pub busy: bool,
    account: Value,
    process: Option<Process>,
    stderr: Arc<Mutex<String>>,
    always_allow: HashSet<String>,
    /// Messages sent while a turn ran, waiting for it to end.
    queue: Vec<(String, String, Options)>,
    /// The message the turn now running was sent with: sent again in a new conversation when Claude Code no longer
    /// has this one.
    delivered: Option<(String, String, Options)>,
    requests: u64,
    /// Our questions to Claude Code over the control channel, waiting for its answer.
    waiting: HashMap<String, oneshot::Sender<Result<Value, String>>>,
    /// The `initialize` request's id, and Claude Code's answer to it: its models, agents and commands (skills).
    init_request: Option<String>,
    pub capabilities: Option<Value>,
    /// What of the subagents is already in Output, Claude Agents.
    logged: AgentLog,
    /// The files Claude changed each turn, and the game states kept before it changed the game (Keep / Undo).
    pub edits: super::edits::EditTracker,
}

/// What of the subagents is already written to Output, Claude Agents.
#[derive(Default)]
pub struct AgentLog {
    /// Tool calls (agents too): the status last written.
    tools: HashMap<String, ToolStatus>,
    /// Messages and thinking written whole.
    texts: HashSet<String>,
}

/// The lines for Output, Claude Agents since `log` was last brought up to date: every subagent's task, what it says
/// (each message once it is whole: the agent went on, or finished), each tool it runs and its result's state, and its
/// report in full. The main chat's own steps are not written: the chat shows them.
pub fn agent_log(items: &[ChatItem], log: &mut AgentLog) -> Vec<String> {
    let label_of = |id: &str| {
        items.iter().find_map(|i| match i {
            ChatItem::Tool { id: t, input, .. } if t == id => Some(agent_label(input)),
            _ => None,
        })
    };
    let running = |id: &str| {
        items.iter().any(
            |i| matches!(i, ChatItem::Tool { id: t, status: ToolStatus::Running, .. } if t == id),
        )
    };
    let block = |lines: &mut Vec<String>, label: &str, head: &str, text: &str| {
        let mut rest = text.trim().lines();
        let first = rest.next().unwrap_or_default();
        lines.push(format!("[{label}] {head}{first}"));
        lines.extend(rest.map(|l| format!("[{label}]     {l}")));
    };
    let (mut lines, mut ends) = (Vec::new(), Vec::new());
    for (n, item) in items.iter().enumerate() {
        match item {
            ChatItem::Tool {
                id,
                name,
                input,
                status,
                result,
                parent,
                ..
            } => {
                if log.tools.get(id) == Some(status) {
                    continue;
                }
                if is_agent_tool(name) {
                    let label = agent_label(input);
                    if !log.tools.contains_key(id) {
                        let by = parent.as_deref().and_then(label_of);
                        lines.push(match by {
                            Some(by) => format!("[{label}] started (by {by})"),
                            None => format!("[{label}] started"),
                        });
                        if let Some(task) = input.get("prompt").and_then(Value::as_str) {
                            block(&mut lines, &label, "task: ", task);
                        }
                    }
                    // After its last words, which come later in the list.
                    if *status != ToolStatus::Running {
                        let word = if *status == ToolStatus::Done {
                            "finished"
                        } else {
                            "failed"
                        };
                        match result.as_deref().filter(|r| !r.trim().is_empty()) {
                            Some(r) => block(&mut ends, &label, &format!("{word}: "), r),
                            None => ends.push(format!("[{label}] {word}")),
                        }
                    }
                } else if let Some(agent) = parent.as_deref().and_then(label_of) {
                    let d = super::display::describe_tool(name, input);
                    let what = format!(
                        "{}{}",
                        d.verb,
                        d.target.map(|t| format!(" {t}")).unwrap_or_default()
                    );
                    lines.push(match status {
                        ToolStatus::Running => format!("[{agent}] → {what}"),
                        ToolStatus::Done => format!("[{agent}] ✓ {what}"),
                        ToolStatus::Error => format!("[{agent}] ✗ {what}"),
                    });
                }
                log.tools.insert(id.clone(), *status);
            }
            ChatItem::Text {
                id,
                text,
                parent: Some(p),
            }
            | ChatItem::Thinking {
                id,
                text,
                parent: Some(p),
            } => {
                if log.texts.contains(id) {
                    continue;
                }
                // Whole once the agent has gone on to something else, or is done.
                let went_on = items[n + 1..]
                    .iter()
                    .any(|i| super::item_parent(i) == Some(p.as_str()));
                if went_on || !running(p) {
                    if !text.trim().is_empty() {
                        let label = label_of(p).unwrap_or_else(|| "Agent".into());
                        let head = if matches!(item, ChatItem::Thinking { .. }) {
                            "thinking: "
                        } else {
                            "says: "
                        };
                        block(&mut lines, &label, head, text);
                    }
                    log.texts.insert(id.clone());
                }
            }
            _ => {}
        }
    }
    lines.extend(ends);
    lines
}

/// The Output channel the subagents' steps go to, so every agent can be followed as it works.
pub const AGENTS_CHANNEL: &str = "Claude Agents";

/// What an agent is called in the log and on its card: its task's description, else its type.
pub fn agent_label(input: &Value) -> String {
    let s = |k: &str| {
        input
            .get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
    };
    s("description")
        .or_else(|| s("subagent_type"))
        .unwrap_or("Agent")
        .to_owned()
}

/// Whether a tool call starts a subagent.
pub fn is_agent_tool(name: &str) -> bool {
    matches!(name, "Task" | "Agent")
}

/// An answer Claude Code owes over the control channel: what it said, or why it could not.
pub type Answered = oneshot::Receiver<Result<Value, String>>;

/// The session changed (items, busy): views draw again.
pub struct Changed;
impl EventEmitter<Changed> for ChatSession {}

impl ChatSession {
    pub fn new(id: String) -> Self {
        Self {
            id,
            title: "New Chat".into(),
            created: now_ms(),
            updated: now_ms(),
            transcript: Transcript::default(),
            busy: false,
            account: Value::Null,
            process: None,
            stderr: Arc::new(Mutex::new(String::new())),
            always_allow: HashSet::new(),
            queue: Vec::new(),
            delivered: None,
            requests: 0,
            waiting: HashMap::new(),
            init_request: None,
            capabilities: None,
            logged: AgentLog::default(),
            edits: super::edits::EditTracker::default(),
        }
    }

    /// A saved chat (the web build's or this one's), or a new one when there is none.
    pub fn load(id: &str) -> Self {
        let mut session = Self::new(id.to_owned());
        let Some(saved) = std::fs::read_to_string(chats_dir().join(format!("{id}.json")))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            return session;
        };
        session.title = saved
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("New Chat")
            .to_owned();
        session.created = saved
            .get("created")
            .and_then(Value::as_u64)
            .unwrap_or(session.created);
        session.updated = saved
            .get("updated")
            .and_then(Value::as_u64)
            .unwrap_or(session.updated);
        session.account = saved.get("account").cloned().unwrap_or(Value::Null);
        let items = saved
            .get("items")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(ChatItem::from_json).collect())
            .unwrap_or_default();
        session.transcript = Transcript::new(items);
        // What the saved chat's agents did is history: Output gets only what happens from here on.
        agent_log(&session.transcript.items, &mut session.logged);
        session.transcript.images = saved
            .get("images")
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .map(|(k, v)| {
                        let paths = v
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|p| p.as_str().map(str::to_owned))
                            .collect();
                        (k.clone(), paths)
                    })
                    .collect()
            })
            .unwrap_or_default();
        session.transcript.session_id = saved
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        session
    }

    pub fn save(&self) {
        if self.transcript.items.is_empty() {
            return;
        }
        let saved = json!({
            "id": self.id, "title": self.title, "created": self.created, "updated": self.updated,
            "sessionId": self.transcript.session_id,
            "items": self.transcript.items.iter().map(ChatItem::to_json).collect::<Vec<_>>(),
            "account": self.account,
            "images": self.transcript.images,
        });
        let dir = chats_dir();
        let _ = std::fs::create_dir_all(&dir);
        let _ = crate::base::safe_file::write_quick(
            &dir.join(format!("{}.json", self.id)),
            saved.to_string().as_bytes(),
        );
    }

    pub fn delete_saved(id: &str) {
        let _ = std::fs::remove_file(chats_dir().join(format!("{id}.json")));
    }

    fn notice(&mut self, error: bool, text: impl Into<String>, cx: &mut Context<Self>) {
        let id = self.transcript.next_id("notice");
        self.transcript.upsert(ChatItem::Notice {
            id,
            error,
            text: text.into(),
        });
        cx.emit(Changed);
        cx.notify();
    }

    fn write(&mut self, message: &Value) {
        if let Some(p) = &mut self.process {
            let _ = writeln!(p.stdin, "{message}");
            let _ = p.stdin.flush();
        }
    }

    fn request_id(&mut self) -> String {
        self.requests += 1;
        format!("cds-{:x}", self.requests)
    }

    /// Starts Claude Code for these options (again, if they changed), resuming the conversation.
    fn start(&mut self, options: &Options, cx: &mut Context<Self>) -> bool {
        if self
            .process
            .as_ref()
            .is_some_and(|p| p.fingerprint == *options)
        {
            return true;
        }
        self.stop();
        let Some(path) = find_claude_cli(options.claude_path.as_deref()) else {
            self.notice(
                true,
                "Claude Code is not installed (or not where the chat.claude.path setting says). Install it and sign in \
                 with `claude auth login`, then send again.",
                cx,
            );
            return false;
        };
        let cwd = options
            .cwd
            .clone()
            .filter(|p| p.is_dir())
            .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("."));
        let auth = match &options.auth {
            Ok(a) => a.clone(),
            Err(e) => {
                self.notice(true, e.clone(), cx);
                return false;
            }
        };
        // Claude Code keeps a conversation in its configuration folder: on another account it starts afresh.
        let account = Value::String(options.account.clone());
        if self.transcript.session_id.is_some()
            && !self.account.is_null()
            && self.account != account
        {
            self.transcript.session_id = None;
            self.notice(
                false,
                "This chat now runs on another account: Claude starts a new conversation and does not see the messages above.",
                cx,
            );
        }
        self.account = account;
        let mut command = Command::new(&path);
        command
            .args(claude_args(options, self.transcript.session_id.as_deref()))
            .current_dir(&cwd)
            .env("CLAUDE_CODE_ENTRYPOINT", "code-designer")
            // The subscription login is used only when no key is in the environment.
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("ANTHROPIC_AUTH_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(server) = super::ui_control::server(cx) {
            command.env(super::ui_control::TOKEN_ENV, &server.token);
        }
        match auth {
            super::accounts::Auth::ApiKey(key) => {
                command.env("ANTHROPIC_API_KEY", key);
            }
            super::accounts::Auth::Subscription(Some(dir)) => {
                command.env("CLAUDE_CONFIG_DIR", dir);
            }
            super::accounts::Auth::Subscription(None) => {}
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = match command.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.notice(true, format!("Claude Code could not start: {e}"), cx);
                return false;
            }
        };
        let (Some(stdin), Some(stdout), Some(mut stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            self.notice(true, "Claude Code could not start: no pipes.", cx);
            return false;
        };
        let (tx, mut rx) = mpsc::unbounded::<Line>();
        // Output is read on threads of its own: a line at a time, each line one JSON message.
        let out_tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let Ok(line) = line else { break };
                if let Ok(v) = serde_json::from_str::<Value>(line.trim())
                    && out_tx.unbounded_send(Line::Out(v)).is_err()
                {
                    return;
                }
            }
            let _ = out_tx.unbounded_send(Line::Exit(None));
        });
        let errors = self.stderr.clone();
        if let Ok(mut e) = errors.lock() {
            e.clear();
        }
        std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Ok(mut e) = errors.lock() {
                    e.push_str(&String::from_utf8_lossy(&buf[..n]));
                    keep_end(&mut e, 4000);
                }
            }
        });
        let reader = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Some(line) = rx.next().await {
                let alive = this.update(cx, |this, cx| match line {
                    Line::Out(v) => this.handle(v, cx),
                    Line::Exit(code) => this.exited(code, cx),
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        self.process = Some(Process {
            child,
            stdin,
            fingerprint: options.clone(),
            _reader: reader,
        });
        let id = self.request_id();
        // A PreToolUse hook on file edits and on tools that change the game: each file is saved before Claude changes
        // it, and the game's state before Claude first changes it in a turn (Keep / Undo, restore).
        self.write(&json!({ "type": "control_request", "request_id": id, "request": {
            "subtype": "initialize",
            "hooks": { "PreToolUse": [{ "matcher": super::edits::hook_matcher(), "hookCallbackIds": [super::edits::SNAPSHOT_HOOK] }] },
        } }));
        self.init_request = Some(id);
        true
    }

    fn exited(&mut self, code: Option<i32>, cx: &mut Context<Self>) {
        let Some(mut p) = self.process.take() else {
            return;
        };
        let code = code.or_else(|| p.child.wait().ok().and_then(|s| s.code()));
        self.transcript.settle();
        cx.emit(Changed);
        cx.notify();
        if self.busy {
            let detail: String = self
                .stderr
                .lock()
                .map(|e| {
                    e.trim()
                        .lines()
                        .rev()
                        .take(3)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default();
            let code = code.map(|c| c.to_string()).unwrap_or_else(|| "?".into());
            self.notice(
                true,
                format!(
                    "Claude Code stopped (exit code {code}).{}",
                    if detail.is_empty() {
                        String::new()
                    } else {
                        format!("\n{detail}")
                    }
                ),
                cx,
            );
            self.set_busy(false, cx);
            self.next_in_queue(cx);
        }
    }

    pub fn stop(&mut self) {
        // Questions it had not answered get no answer now.
        self.waiting.clear();
        if let Some(mut p) = self.process.take() {
            let _ = p.child.kill();
            let _ = p.child.wait();
            self.transcript.settle();
        }
    }

    fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        let changed = self.busy != busy;
        self.busy = busy;
        cx.emit(Changed);
        cx.notify();
        if changed {
            // What shows AI activity elsewhere (the Emulator card's amber) reads this, so every window redraws:
            // a turn working only through an emulator's MCP tools makes no Studio tool call that would.
            cx.refresh_windows();
        }
    }

    fn handle(&mut self, line: Value, cx: &mut Context<Self>) {
        match line.get("type").and_then(Value::as_str) {
            Some("control_request") => {
                let id = line
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                self.control_request(id, line.get("request").cloned().unwrap_or(Value::Null), cx);
                return;
            }
            Some("control_response") => {
                let r = line.get("response").cloned().unwrap_or(Value::Null);
                let id = r
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if self.init_request.as_deref() == Some(id) {
                    if let Some(answer) = r.get("response").filter(|a| a.is_object()) {
                        self.capabilities = Some(answer.clone());
                        cx.emit(Changed);
                    }
                    return;
                }
                if let Some(tx) = self.waiting.remove(id) {
                    let _ = tx.send(
                        if r.get("subtype").and_then(Value::as_str) == Some("error") {
                            Err(r
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("Claude Code refused the request")
                                .to_owned())
                        } else {
                            Ok(r.get("response").cloned().unwrap_or(json!({})))
                        },
                    );
                }
                return;
            }
            Some("control_cancel_request") => {
                if let Some(id) = line.get("request_id").and_then(Value::as_str) {
                    self.transcript.withdraw(id);
                    cx.emit(Changed);
                    cx.notify();
                }
                return;
            }
            Some("result") if lost_conversation(&line) && self.transcript.session_id.is_some() => {
                // Claude Code no longer has the conversation this chat resumes (it keeps them by folder and account,
                // and may have removed it): the message goes again in a new one instead of every turn failing.
                self.stop();
                self.transcript.session_id = None;
                self.notice(
                    false,
                    "Claude Code no longer has this chat's conversation, so Claude starts a new one: it does not see the messages above.",
                    cx,
                );
                self.busy = false;
                if let Some((id, text, options)) = self.delivered.take() {
                    self.deliver(id, text, options, cx);
                }
                self.save();
                cx.emit(Changed);
                cx.notify();
                return;
            }
            _ => {}
        }
        self.transcript.ingest(&line);
        self.track_edits();
        self.log_agents(cx);
        if line.get("type").and_then(Value::as_str) == Some("result") {
            self.updated = now_ms();
            self.busy = false;
            self.save();
            self.next_in_queue(cx);
            // The turn is over: what shows AI activity goes back (unless a queued message started another).
            cx.refresh_windows();
        }
        cx.emit(Changed);
        cx.notify();
    }

    fn cwd(&self) -> Option<std::path::PathBuf> {
        self.process
            .as_ref()
            .and_then(|p| p.fingerprint.cwd.clone())
    }

    /// Before a file edit or a change to the game runs (the snapshot hook): the file is saved, or the game's state
    /// (once a turn); then the tool may run.
    fn before_tool(&mut self, request_id: String, input: Value, cx: &mut Context<Self>) {
        let tool = input
            .get("tool_name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let tool_input = input.get("tool_input").cloned().unwrap_or(Value::Null);
        if let Some(path) = super::edits::edited_path(&tool, &tool_input, self.cwd().as_deref()) {
            self.edits.snapshot(&path);
        }
        let needs_state = super::edits::writes_game(&tool)
            && self.edits.current().is_some_and(|t| t.state.is_none());
        if !needs_state {
            self.respond(&request_id, json!({}));
            return;
        }
        let weak = cx.entity().downgrade();
        crate::platform::ai_tools::save_game(
            cx,
            Box::new(move |path, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if let Some(t) = this.edits.current() {
                        t.state = path;
                    }
                    this.respond(&request_id, json!({}));
                    let last = this.edits.turns.len().saturating_sub(1);
                    this.emit_edits(last, cx);
                });
            }),
        );
    }

    /// Edits seen in the stream: saved as they start (when the hook did not run), listed once they ran.
    fn track_edits(&mut self) {
        let cwd = self.cwd();
        let recent: Vec<(String, Value, ToolStatus)> = self
            .transcript
            .items
            .iter()
            .rev()
            .take(12)
            .filter_map(|i| match i {
                ChatItem::Tool {
                    name,
                    input,
                    status,
                    ..
                } if super::edits::EDIT_TOOLS.contains(&name.as_str()) => {
                    Some((name.clone(), input.clone(), *status))
                }
                _ => None,
            })
            .collect();
        let mut news = false;
        for (name, input, status) in recent {
            let Some(path) = super::edits::edited_path(&name, &input, cwd.as_deref()) else {
                continue;
            };
            match status {
                ToolStatus::Running => {
                    self.edits.snapshot(&path);
                }
                ToolStatus::Done => news |= self.edits.applied(&path),
                _ => {}
            }
        }
        if news {
            let last = self.edits.turns.len().saturating_sub(1);
            self.put_card(last);
        }
    }

    /// A turn's changed-files card, in the transcript.
    fn put_card(&mut self, turn: usize) {
        if let Some((id, value)) = self.edits.card(turn) {
            self.transcript.upsert(ChatItem::Other { id, value });
        }
    }

    fn emit_edits(&mut self, turn: usize, cx: &mut Context<Self>) {
        self.put_card(turn);
        self.save();
        cx.emit(Changed);
        cx.notify();
    }

    /// The turn a message started, in this run's edits (none for a chat reopened since: its edits were not kept).
    fn turn_of(&self, user_item_id: &str) -> Option<usize> {
        self.edits
            .turns
            .iter()
            .position(|t| t.user_item_id == user_item_id)
    }

    /// Whether a message's changed files can still be kept or undone (they were changed in this run).
    pub fn edits_live(&self, user_item_id: &str) -> bool {
        self.turn_of(user_item_id).is_some()
    }

    /// Keeps a turn's change to a file (or all its changes).
    pub fn keep_edit(
        &mut self,
        user_item_id: &str,
        path: Option<&std::path::Path>,
        cx: &mut Context<Self>,
    ) {
        let Some(turn) = self.turn_of(user_item_id) else {
            return;
        };
        self.edits.keep(turn, path);
        self.emit_edits(turn, cx);
    }

    /// Puts a file (or every file) a turn changed back as it was.
    pub fn undo_edit(
        &mut self,
        user_item_id: &str,
        path: Option<&std::path::Path>,
        cx: &mut Context<Self>,
    ) {
        let Some(turn) = self.turn_of(user_item_id) else {
            return;
        };
        let problems = self.edits.undo(turn, path);
        self.emit_edits(turn, cx);
        for problem in problems {
            self.notice(true, problem, cx);
        }
        cx.refresh_windows();
    }

    /// Loads the game state kept before a message's turn changed the game (the card names the file, so this works
    /// in a chat reopened later too).
    pub fn load_state(
        &mut self,
        user_item_id: &str,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        let id = user_item_id.to_owned();
        crate::platform::ai_tools::load_game(
            cx,
            path,
            Box::new(move |r, cx| {
                let _ = weak.update(cx, |this, cx| {
                    match r {
                        Ok(text) => {
                            if let Some(turn) = this.turn_of(&id) {
                                this.edits.turns[turn].state_loaded = true;
                                this.put_card(turn);
                            } else if let Some(ChatItem::Other { value, .. }) =
                                this.transcript.get(&format!("edits:{id}")).cloned()
                            {
                                let mut value = value;
                                value["stateLoaded"] = json!(true);
                                this.transcript.upsert(ChatItem::Other {
                                    id: format!("edits:{id}"),
                                    value,
                                });
                            }
                            this.notice(false, text, cx);
                        }
                        Err(e) => {
                            this.notice(true, format!("The state could not be loaded: {e}"), cx)
                        }
                    }
                    this.save();
                    cx.emit(Changed);
                    cx.notify();
                });
            }),
        );
    }

    /// Whether files (or the game) changed since a message, so it can be restored to before it.
    pub fn can_restore(&self, user_item_id: &str) -> bool {
        self.edits.changed_since(user_item_id)
    }

    /// Puts every file changed since a message back as it was before it (the game too, when its state was kept).
    pub fn restore_to(&mut self, user_item_id: &str, cx: &mut Context<Self>) {
        let super::edits::Restored {
            files,
            problems,
            state,
        } = self.edits.restore_to(user_item_id);
        for turn in 0..self.edits.turns.len() {
            self.put_card(turn);
        }
        let n = files.len();
        let none_changed = problems.is_empty();
        for problem in problems {
            self.notice(true, problem, cx);
        }
        self.notice(
            false,
            if n == 0 && none_changed {
                "No files had changed since that message.".to_owned()
            } else if n == 0 {
                "No files were restored.".to_owned()
            } else {
                format!(
                    "Restored {} to before that message.",
                    if n == 1 {
                        "1 file".to_owned()
                    } else {
                        format!("{n} files")
                    }
                )
            },
            cx,
        );
        if let Some(path) = state {
            let owner = self
                .edits
                .turns
                .iter()
                .find(|t| t.state.as_ref() == Some(&path))
                .map(|t| t.user_item_id.clone())
                .unwrap_or_default();
            self.load_state(&owner, path, cx);
        }
        self.save();
        cx.refresh_windows();
    }

    /// Writes what each subagent did since the last line to Output, Claude Agents.
    fn log_agents(&mut self, cx: &mut Context<Self>) {
        for line in agent_log(&self.transcript.items, &mut self.logged) {
            let at = crate::platform::output::timestamp();
            crate::platform::output::append(cx, AGENTS_CHANNEL, format!("{at} {line}"));
        }
    }

    fn respond(&mut self, request_id: &str, response: Value) {
        self.write(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": response } }));
    }

    fn control_request(&mut self, request_id: String, request: Value, cx: &mut Context<Self>) {
        match request.get("subtype").and_then(Value::as_str) {
            Some("hook_callback")
                if request.get("callback_id").and_then(Value::as_str)
                    == Some(super::edits::SNAPSHOT_HOOK) =>
            {
                self.before_tool(
                    request_id,
                    request.get("input").cloned().unwrap_or(Value::Null),
                    cx,
                )
            }
            // Hooks we did not ask for: an empty answer lets the tool run.
            Some("hook_callback") => self.respond(&request_id, json!({})),
            Some("can_use_tool") => {
                let tool = request
                    .get("tool_name")
                    .and_then(Value::as_str)
                    .unwrap_or("tool")
                    .to_owned();
                let input = request.get("input").cloned().unwrap_or(json!({}));
                if self.always_allow.contains(&permission_key(&tool, &input)) {
                    self.respond(
                        &request_id,
                        json!({ "behavior": "allow", "updatedInput": input }),
                    );
                    return;
                }
                self.transcript.upsert(ChatItem::Permission {
                    id: request_id,
                    tool_name: tool,
                    input,
                    status: Answer::Pending,
                });
                cx.emit(Changed);
                cx.notify();
            }
            other => {
                let error = format!("Unsupported request: {}", other.unwrap_or("?"));
                self.write(&json!({ "type": "control_response", "response": { "subtype": "error", "request_id": request_id, "error": error } }));
            }
        }
    }

    /// The user's answer to an approval request. A question (AskUserQuestion) is answered with `answers` (question →
    /// the chosen label); an approved plan (ExitPlanMode) may move the session to `mode`; a denial may say why.
    pub fn answer(
        &mut self,
        request_id: &str,
        decision: Decision,
        answers: Option<serde_json::Map<String, Value>>,
        mode: Option<&str>,
        message: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let Some(ChatItem::Permission {
            tool_name,
            input,
            status: Answer::Pending,
            ..
        }) = self.transcript.get(request_id).cloned()
        else {
            return;
        };
        if decision == Decision::Deny {
            let message = match message.map(str::trim).filter(|m| !m.is_empty()) {
                Some(m) => format!("The user declined this and said: {m}"),
                None if tool_name == "ExitPlanMode" => {
                    "The user wants to keep planning. Ask what to change, or refine the plan."
                        .into()
                }
                None => "The user declined this action.".into(),
            };
            self.respond(
                request_id,
                json!({ "behavior": "deny", "message": message }),
            );
        } else {
            if decision == Decision::Always {
                self.always_allow.insert(permission_key(&tool_name, &input));
            }
            let mut updated = input.clone();
            if let (Some(answers), Some(obj)) = (answers, updated.as_object_mut())
                && tool_name == "AskUserQuestion"
            {
                obj.insert("answers".into(), Value::Object(answers));
            }
            let mut response = json!({ "behavior": "allow", "updatedInput": updated });
            if let Some(mode) = mode.filter(|_| tool_name == "ExitPlanMode") {
                response["updatedPermissions"] =
                    json!([{ "type": "setMode", "mode": mode, "destination": "session" }]);
            }
            self.respond(request_id, response);
        }
        self.transcript.upsert(ChatItem::Permission {
            id: request_id.to_owned(),
            tool_name,
            input,
            status: if decision == Decision::Deny {
                Answer::Denied
            } else {
                Answer::Allowed
            },
        });
        cx.emit(Changed);
        cx.notify();
    }

    /// Asks the running Claude Code something over the control channel (`get_context_usage`, `get_usage`).
    fn query(&mut self, request: Value) -> Answered {
        let (tx, rx) = oneshot::channel();
        if self.process.is_none() {
            let _ = tx.send(Err("Claude Code is not running".into()));
            return rx;
        }
        let id = self.request_id();
        self.waiting.insert(id.clone(), tx);
        self.write(&json!({ "type": "control_request", "request_id": id, "request": request }));
        rx
    }

    /// What fills this chat's context and what the session has used, as /context and /usage show them. Starts
    /// Claude Code for the chat (resuming it) when it is not running; a running turn is asked as it is.
    pub fn usage(
        &mut self,
        options: &Options,
        cx: &mut Context<Self>,
    ) -> Option<(Answered, Answered)> {
        if !self.busy && !self.start(options, cx) {
            return None;
        }
        Some((
            self.query(json!({ "subtype": "get_context_usage", "detail": "full" })),
            self.query(json!({ "subtype": "get_usage", "skip_behaviors": true })),
        ))
    }

    /// Sends a message. While a turn runs it waits in a queue and goes when the turn ends.
    pub fn send(
        &mut self,
        text: String,
        attachments: Vec<String>,
        options: Options,
        cx: &mut Context<Self>,
    ) {
        if self.title == "New Chat" {
            let title: String = text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(60)
                .collect();
            if !title.is_empty() {
                self.title = title;
            }
        }
        let queued = self.busy || !self.queue.is_empty();
        let id = self.transcript.next_id("user");
        if !attachments.is_empty() {
            self.transcript.images.insert(id.clone(), attachments);
        }
        self.transcript.upsert(ChatItem::User {
            id: id.clone(),
            text: text.clone(),
            queued,
        });
        cx.emit(Changed);
        cx.notify();
        if queued {
            self.queue.push((id, text, options));
            return;
        }
        self.deliver(id, text, options, cx);
    }

    /// Withdraws a message still waiting in the queue.
    pub fn unqueue(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let Some(i) = self.queue.iter().position(|q| q.0 == item_id) else {
            return;
        };
        self.queue.remove(i);
        self.transcript.remove(item_id);
        cx.emit(Changed);
        cx.notify();
    }

    fn next_in_queue(&mut self, cx: &mut Context<Self>) {
        if !self.queue.is_empty() {
            let (id, text, options) = self.queue.remove(0);
            self.deliver(id, text, options, cx);
        }
    }

    fn deliver(&mut self, item_id: String, text: String, options: Options, cx: &mut Context<Self>) {
        // A queued message moves to where it is sent: after the turn it waited for.
        if let Some(ChatItem::User { queued: true, .. }) = self.transcript.get(&item_id) {
            self.transcript.remove(&item_id);
            self.transcript.upsert(ChatItem::User {
                id: item_id.clone(),
                text: text.clone(),
                queued: false,
            });
        }
        self.edits.start_turn(&item_id);
        self.delivered = Some((item_id.clone(), text.clone(), options.clone()));
        self.set_busy(true, cx);
        if !self.start(&options, cx) {
            self.set_busy(false, cx);
            self.save();
            return;
        }
        let session = self.transcript.session_id.clone().unwrap_or_default();
        // Attached pictures go first as image blocks, then the text.
        let pictures: Vec<Value> = self
            .transcript
            .images
            .get(&item_id)
            .into_iter()
            .flatten()
            .filter_map(|p| super::images::block(std::path::Path::new(p)))
            .collect();
        // What Studio has now goes with the message, for Claude only (the chat shows what was typed).
        let text = match studio_context(cx) {
            Some(c) if !text.trim().is_empty() => {
                format!("{text}\n\n<studio-context>\n{c}\n</studio-context>")
            }
            _ => text,
        };
        let content = if pictures.is_empty() {
            Value::String(text)
        } else {
            let mut blocks = pictures;
            if !text.is_empty() {
                blocks.push(json!({ "type": "text", "text": text }));
            }
            Value::Array(blocks)
        };
        self.write(&json!({
            "type": "user", "message": { "role": "user", "content": content }, "parent_tool_use_id": null, "session_id": session,
        }));
    }

    pub fn interrupt(&mut self) {
        if self.process.is_some() && self.busy {
            let id = self.request_id();
            self.write(&json!({ "type": "control_request", "request_id": id, "request": { "subtype": "interrupt" } }));
        }
    }
}

impl Drop for ChatSession {
    fn drop(&mut self) {
        self.stop();
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Decision {
    Allow,
    Always,
    Deny,
}

/// What Studio has now (`platform::ai_tools::context`), when chat.studioContext is on.
fn studio_context(cx: &App) -> Option<String> {
    if !crate::platform::configuration::get_bool(cx, "chat.studioContext") {
        return None;
    }
    crate::platform::ai_tools::context(cx)
}

/// A failed result because the conversation to resume is gone ("No conversation found with session ID: …").
fn lost_conversation(result: &Value) -> bool {
    result.get("is_error").and_then(Value::as_bool) == Some(true)
        && result
            .get("errors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|e| e.contains("No conversation found"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_claude_code_as_the_web_build_does() {
        let options = Options {
            model: "opus".into(),
            effort: "default".into(),
            permission_mode: "plan".into(),
            ..Default::default()
        };
        let args = claude_args(&options, Some("s1"));
        assert_eq!(
            &args[..5],
            [
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json"
            ]
        );
        assert!(args.windows(2).any(|w| w == ["--permission-mode", "plan"]));
        assert!(args.windows(2).any(|w| w == ["--model", "opus"]));
        assert!(!args.iter().any(|a| a == "--effort"));
        assert!(args.windows(2).any(|w| w == ["--resume", "s1"]));
        assert!(lost_conversation(&json!({
            "type": "result", "is_error": true, "subtype": "error_during_execution",
            "errors": ["No conversation found with session ID: 5b3d6a33"],
        })));
        assert!(!lost_conversation(
            &json!({"type": "result", "is_error": true, "errors": ["other"]})
        ));
        let ask = Options {
            permission_mode: "ask".into(),
            ..Default::default()
        };
        assert!(
            !claude_args(&ask, None)
                .iter()
                .any(|a| a == "--permission-mode")
        );
    }

    #[test]
    fn writes_every_subagents_whole_conversation_to_output() {
        let mut t = Transcript::new(Vec::new());
        let mut log = AgentLog::default();
        let assistant = |id: &str, parent: Value, content: Value| {
            json!({ "type": "assistant", "parent_tool_use_id": parent,
                    "message": { "id": id, "role": "assistant", "content": content } })
        };
        let result = |tool: &str, parent: Value, text: &str| {
            json!({ "type": "user", "parent_tool_use_id": parent, "message": { "role": "user", "content": [
                { "type": "tool_result", "tool_use_id": tool, "content": text } ] } })
        };
        let mut step = |t: &mut Transcript, line: Value| {
            t.ingest(&line);
            agent_log(&t.items, &mut log)
        };
        // The chat starts an agent; its task is written with it. The chat's own words are not.
        let lines = step(
            &mut t,
            assistant(
                "m1",
                Value::Null,
                json!([
                    { "type": "text", "text": "Let me look." },
                    { "type": "tool_use", "id": "task1", "name": "Agent", "input": {
                        "description": "Find the pad read", "subagent_type": "Explore",
                        "prompt": "Search for scePadRead.\nList the callers." } }
                ]),
            ),
        );
        assert_eq!(
            lines,
            [
                "[Find the pad read] started",
                "[Find the pad read] task: Search for scePadRead.",
                "[Find the pad read]     List the callers.",
            ]
        );
        // The agent speaks and runs a tool: its words are whole once it goes on.
        let lines = step(
            &mut t,
            assistant(
                "m2",
                json!("task1"),
                json!([
                    { "type": "text", "text": "Searching the ELF." },
                    { "type": "tool_use", "id": "g1", "name": "Grep", "input": { "pattern": "scePadRead" } }
                ]),
            ),
        );
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], "[Find the pad read] says: Searching the ELF.");
        assert!(lines[1].starts_with("[Find the pad read] → "), "{lines:?}");
        let lines = step(&mut t, result("g1", json!("task1"), "2 matches"));
        assert!(lines[0].starts_with("[Find the pad read] ✓ "), "{lines:?}");
        // Its last words, while it still runs, wait until they are whole (here: until it finishes).
        let lines = step(
            &mut t,
            assistant(
                "m3",
                json!("task1"),
                json!([{ "type": "text", "text": "Two callers." }]),
            ),
        );
        assert!(lines.is_empty(), "{lines:?}");
        let lines = step(
            &mut t,
            result("task1", Value::Null, "Callers: 0x100 and 0x200."),
        );
        assert_eq!(
            lines,
            [
                "[Find the pad read] says: Two callers.",
                "[Find the pad read] finished: Callers: 0x100 and 0x200.",
            ]
        );
        // Nothing twice.
        assert!(agent_log(&t.items, &mut log).is_empty());
    }

    #[test]
    fn always_allows_a_command_exactly_and_other_tools_by_name() {
        assert_eq!(
            permission_key("Bash", &json!({"command": "npm test"})),
            "Bash:npm test"
        );
        assert_eq!(permission_key("Edit", &json!({"file_path": "a"})), "Edit");
        assert!(is_chat_id(&new_id()));
        assert!(!is_chat_id("../x"));
    }

    #[test]
    fn a_long_error_output_is_cut_between_characters() {
        let mut text = "é".repeat(5);
        keep_end(&mut text, 5);
        assert_eq!(text, "éé");
        keep_end(&mut text, 5);
        assert_eq!(text, "éé");
    }
}
