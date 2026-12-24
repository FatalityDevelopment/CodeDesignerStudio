//! A chat session (`server/src/chat/session.ts`, without the server): one Claude Code process in stream-json mode,
//! launched with the user's own Claude Code login, or Codex (ChatGPT) or Gemini CLI, whose messages `engine.rs`
//! translates to and from Claude Code's. Messages go in on its stdin; its output becomes transcript items;
//! approvals it asks for over its control channel are shown in the chat and answered from there. Chats are saved
//! where the web build saves them (`%APPDATA%\CodeDesignerStudio\chats`), so they come back after a restart, open in
//! either build, and continue with --resume.

use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures::{
    StreamExt,
    channel::{mpsc, oneshot},
};
use gpui_kit::{App, AsyncApp, Context, EventEmitter, Task, WeakEntity};
use serde_json::{Value, json};

use crate::contrib::console::patches;

use super::{
    engine::{self, Adapter, Engine, Event, Launch},
    transcript::{Answer, ChatItem, ToolStatus, Transcript},
};

/// What a message is sent with: the chat's settings when it was sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    /// Who answers.
    pub engine: Engine,
    pub cwd: Option<PathBuf>,
    /// Another folder Claude may work in: the open one, when the chat goes on in the folder it began in.
    pub add_dir: Option<PathBuf>,
    /// A model alias or name; "default" leaves it to the engine's program.
    pub model: String,
    pub effort: String,
    /// "ask" asks before edits and commands; the others are Claude Code's permission modes.
    pub permission_mode: String,
    /// Where the engine's program is, when set.
    pub path: Option<PathBuf>,
    /// The MCP servers Code Designer adds itself (the studio server), as Claude Code's --mcp-config takes them.
    pub mcp_config: Option<String>,
    /// Tools Claude may not use (servers switched off: mcp__<name>).
    pub disallowed: Vec<String>,
    /// Tools Claude may use without asking (Studio's tools that only look).
    pub allowed: Vec<String>,
    /// How Claude Code signs in (Accounts): an error says why it cannot.
    pub auth: Result<super::accounts::Auth, String>,
    /// The account the conversation belongs to (chat.claude.account, or the other engines' ids), saved with the chat.
    pub account: String,
    /// Gemini's API key, when Accounts has one (an error says why it cannot be read).
    pub gemini_key: Result<Option<String>, String>,
    /// The user lets Gemini CLI trust the folder it works in (`placed` fills it in).
    pub trusted: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            engine: Engine::Claude,
            cwd: None,
            add_dir: None,
            model: String::new(),
            effort: String::new(),
            permission_mode: String::new(),
            path: None,
            mcp_config: None,
            disallowed: Vec::new(),
            allowed: Vec::new(),
            auth: Ok(super::accounts::Auth::Subscription(None)),
            account: "subscription".into(),
            gemini_key: Ok(None),
            trusted: false,
        }
    }
}

/// What Claude is told of where its replies show, so it writes them for it. One line, without quotes: it goes on the
/// command line.
const REPLIES: &str = "Your replies show in the chat of Code Designer Studio, a debugger workbench for console games, as Markdown. \
    Name the language of each code block: cds for Code Designer Script, mips, arm or x86 for assembly, listing for disassembly with its addresses, \
    hexdump for memory, codes for raw cheat codes, registers for register values; they are coloured as in the Disassembly. \
    A cds block that starts with an address line gets buttons that open it as a script and apply it to the running game. \
    Write addresses as 0x00123450: they become links to the Disassembly. Link a file as [name](path:line) to open it in the editor. \
    What the studio tools answer (listings, memory, cheats, labels) shows as a card under the call, so do not repeat it whole.";

/// What ends a turn the user stopped.
fn stopped(engine: Engine) -> String {
    format!("You stopped {}.", engine.name())
}

/// Whether a turn's end says the user stopped it.
pub fn is_stopped(text: &str) -> bool {
    Engine::ALL.into_iter().any(|e| stopped(e) == text)
}

/// A stopped turn's result, which Claude Code reports as an error with its own diagnostics, as what it is.
fn stopped_by_user(result: &mut Value, engine: Engine) {
    if result.get("is_error").and_then(Value::as_bool) == Some(true) {
        result["subtype"] = Value::Null;
        result["errors"] = Value::Null;
        result["result"] = stopped(engine).into();
    }
}

/// The command-line arguments for a chat's Claude Code process.
pub fn claude_args(options: &Options, resume: Option<&str>, fork: Option<&str>) -> Vec<String> {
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
    args.extend(["--append-system-prompt".into(), REPLIES.to_owned()]);
    if let Some(dir) = &options.add_dir {
        args.extend(["--add-dir".into(), dir.to_string_lossy().into_owned()]);
    }
    if let Some(config) = &options.mcp_config {
        args.extend(["--mcp-config".into(), config.clone()]);
    }
    if let Some(id) = resume {
        args.extend(["--resume".into(), id.to_owned()]);
        // A copy of the conversation as far as this message, under an id of its own.
        if let Some(at) = fork {
            args.push("--fork-session".into());
            args.extend(["--resume-session-at".into(), at.to_owned()]);
        }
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
        Some(command) if tool == "Bash" || tool == "PowerShell" => {
            // Outside the sandbox it is another thing than the same command in it.
            let beyond = if input.get("dangerouslyDisableSandbox") == Some(&Value::Bool(true)) {
                " (outside the sandbox)"
            } else {
                ""
            };
            format!("{tool}{beyond}:{command}")
        }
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
#[derive(Clone, PartialEq)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub updated: u64,
    /// Claude Code's own id for the conversation.
    pub session_id: Option<String>,
}

/// A saved chat's file as it was last read: when it changed, its size, and what it says.
type ReadFile = (Option<SystemTime>, u64, Option<Summary>);

/// Saved chats, newest first. A file is read again only once it has changed; that can take a while, so what is
/// drawn asks from the background.
pub fn list_chats() -> Vec<Summary> {
    static READ: Mutex<Option<HashMap<PathBuf, ReadFile>>> = Mutex::new(None);
    let files = std::fs::read_dir(chats_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"));
    let mut guard = READ.lock().unwrap_or_else(|e| e.into_inner());
    let mut read = guard.take().unwrap_or_default();
    let mut now = HashMap::new();
    for file in files {
        let path = file.path();
        let (at, len) = file
            .metadata()
            .map(|m| (m.modified().ok(), m.len()))
            .unwrap_or_default();
        let entry = match read.remove(&path) {
            Some(known) if known.0 == at && known.1 == len => known,
            _ => (at, len, summary(&path)),
        };
        now.insert(path, entry);
    }
    let mut out: Vec<Summary> = now.values().filter_map(|r| r.2.clone()).collect();
    *guard = Some(now);
    drop(guard);
    out.sort_by_key(|c| std::cmp::Reverse(c.updated));
    out
}

fn summary(path: &Path) -> Option<Summary> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    Some(Summary {
        id: text("id")?,
        title: text("title").unwrap_or_else(|| "Chat".into()),
        updated: v.get("updated").and_then(Value::as_u64).unwrap_or(0),
        session_id: text("sessionId"),
    })
}

/// While Claude works, the chat is saved this often, so a crash loses little of it.
const SAVE_EVERY: Duration = Duration::from_secs(10);

/// While Claude writes, its words are shown this often.
const TOLD_EVERY: Duration = Duration::from_millis(50);

/// How long an ended Claude Code's last words (why it ended) are waited for.
const LAST_WORDS: Duration = Duration::from_millis(500);

/// Which configuration folder keeps an account's conversations: an added account's own (its id, which the web build
/// saves bare), or Claude Code's own (None), which its sign-in and the API key share.
fn conversation_store(account: &Value) -> Option<&str> {
    match account.as_str()? {
        "subscription" | "apiKey" => None,
        id => Some(id.strip_prefix("claude:").unwrap_or(id)),
    }
}

/// The user's folder, for chats with no folder open.
pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// How Codex or Gemini CLI is started for a chat.
fn other_command(engine: Engine, options: &Options, cwd: &Path) -> Result<Command, String> {
    let launch = engine::find(engine, options.path.as_deref()).ok_or_else(|| {
        format!(
            "{} is not installed (or not where the {} setting says). Install it with `npm install -g {}`, \
             sign in on the Accounts page, then send again.",
            engine.program(),
            engine.path_key(),
            engine.package()
        )
    })?;
    let mut command = launch.command();
    if engine == Engine::ChatGpt {
        command.arg("app-server");
        return Ok(command);
    }
    command.arg("--acp").env("GEMINI_CLI_NO_RELAUNCH", "true");
    // Only with the user's word (Trust This Folder for Gemini): it also makes Gemini CLI follow the folder's own
    // settings, which can name programs to run.
    if options.trusted && super::gemini::trusted(cwd, &home()).is_none() {
        command.arg("--skip-trust");
    }
    if let Some(key) = options.gemini_key.clone()? {
        command.env("GEMINI_API_KEY", key);
    }
    Ok(command)
}

/// What an adapter begins (or goes on with) a conversation with.
fn start_of(
    options: &Options,
    cwd: &Path,
    resume: Option<String>,
    secrets: HashMap<String, String>,
) -> engine::Start {
    let chosen = |s: &str| {
        if s == "default" {
            String::new()
        } else {
            s.to_owned()
        }
    };
    engine::Start {
        cwd: cwd.to_owned(),
        add_dir: options.add_dir.clone(),
        model: chosen(&options.model),
        effort: chosen(&options.effort),
        mode: options.permission_mode.clone(),
        servers: engine::servers(options.mcp_config.as_deref()),
        allowed: options.allowed.clone(),
        secrets,
        resume,
        instructions: REPLIES.to_owned(),
        trusted: options.engine != Engine::Gemini || !super::gemini_distrusts(cwd),
    }
}

enum Line {
    /// What the process wrote.
    Out(Value),
    /// What an adapter wants done about what the chat sent.
    Event(Event),
    Exit,
}

struct Process {
    child: Child,
    stdin: ChildStdin,
    /// Translates for an engine other than Claude Code.
    adapter: Option<Adapter>,
    /// Lines for `handle`, as if the process had written them.
    lines: mpsc::UnboundedSender<Line>,
    fingerprint: Options,
    /// Which start this is: what an earlier process still had to say is not taken for this one's.
    run: u64,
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
    /// The folder the conversation began in: Claude Code goes on with it there.
    pub folder: Option<PathBuf>,
    /// Messages a saved chat still had waiting in its queue, with their pictures: put back in the input.
    pub unsent: Vec<(String, Vec<String>)>,
    /// Where it was said that Gemini CLI has none of Studio's tools.
    distrusted: Option<PathBuf>,
    /// Deleted: not saved again.
    deleted: bool,
    /// The user stopped this turn: its end is no error.
    interrupted: bool,
    saved_at: Option<Instant>,
    /// What was written since is shown when this is done.
    telling: Option<Task<()>>,
    /// How many times it was saved, and which of them the file holds: one written in the background never takes the
    /// place of a later one.
    saves: u64,
    written: Arc<Mutex<u64>>,
    process: Option<Process>,
    runs: u64,
    stderr: Arc<Mutex<String>>,
    always_allow: HashSet<String>,
    /// A branch not begun yet: where in the conversation it came from (still its session id) it branches off.
    fork: Option<String>,
    /// Calls that write the game's memory, running now: where, and what was there (None: the tool tells itself).
    patches: HashMap<String, Option<(patches::Place, Vec<u8>)>>,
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

/// One save of a chat, to write.
struct Save {
    path: PathBuf,
    number: u64,
    written: Arc<Mutex<u64>>,
}

impl Save {
    fn write(self, saved: Value) {
        let text = saved.to_string();
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if *written > self.number {
            return;
        }
        *written = self.number;
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = crate::base::safe_file::write_quick(&self.path, text.as_bytes());
    }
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
            folder: None,
            unsent: Vec::new(),
            distrusted: None,
            deleted: false,
            interrupted: false,
            saved_at: None,
            telling: None,
            saves: 0,
            written: Arc::default(),
            process: None,
            runs: 0,
            stderr: Arc::new(Mutex::new(String::new())),
            always_allow: HashSet::new(),
            fork: None,
            patches: HashMap::new(),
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
        match std::fs::read_to_string(chats_dir().join(format!("{id}.json")))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        {
            Some(saved) => Self::from_saved(id, &saved),
            None => Self::new(id.to_owned()),
        }
    }

    fn from_saved(id: &str, saved: &Value) -> Self {
        let mut session = Self::new(id.to_owned());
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
        session.folder = saved
            .get("folder")
            .and_then(Value::as_str)
            .map(PathBuf::from);
        let is_queued = |v: &&Value| v.get("queued").and_then(Value::as_bool) == Some(true);
        let items = saved.get("items").and_then(Value::as_array);
        let waiting: Vec<(String, String)> = items
            .into_iter()
            .flatten()
            .filter(is_queued)
            .filter_map(|v| {
                let text = |k: &str| Some(v.get(k)?.as_str()?.to_owned());
                Some((text("id")?, text("text")?))
            })
            .collect();
        session.transcript = Transcript::new(
            items
                .into_iter()
                .flatten()
                .filter(|v| !is_queued(v))
                .filter_map(ChatItem::from_json)
                .collect(),
        );
        // Saved while Claude worked: what ran then does not run now.
        session.transcript.settle();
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
        session.fork = saved.get("fork").and_then(Value::as_str).map(str::to_owned);
        session.unsent = waiting
            .into_iter()
            .map(|(id, text)| {
                let pictures = session.transcript.images.remove(&id).unwrap_or_default();
                (text, pictures)
            })
            .collect();
        session
    }

    /// A conversation Claude Code keeps (begun in a terminal), as a new chat that goes on with it.
    pub fn from_cli(id: String, config: &Path, from: &super::resume::CliSession) -> Option<Self> {
        let mut session = Self::new(id);
        session.transcript = super::resume::read_session(config, &from.id)?;
        session.title = from.title.chars().take(60).collect();
        session.updated = from.updated;
        session.folder = Some(from.folder.clone());
        agent_log(&session.transcript.items, &mut session.logged);
        Some(session)
    }

    /// This chat as it was before one of its messages, as a chat of its own (this one stays as it is). Claude goes on
    /// with a copy of the conversation up to there; when there is none to copy, it is given the messages as text.
    pub fn branched(&self, item_id: &str, config: &Path) -> Option<Self> {
        let items = &self.transcript.items;
        let at = items.iter().position(|i| i.id() == item_id)?;
        let ChatItem::User { text, .. } = &items[at] else {
            return None;
        };
        let same = |i: &&ChatItem| matches!(i, ChatItem::User { text: t, queued: false, .. } if t.trim() == text.trim());
        let later = items[at + 1..].iter().filter(same).count();
        let answered = super::resume::has_answer(&items[..at]);
        // Itself not begun yet: it branches off the same conversation.
        let fork = self
            .transcript
            .session_id
            .as_deref()
            .filter(|_| {
                answered
                    && self
                        .account
                        .as_str()
                        .map(Engine::of_account)
                        .unwrap_or_default()
                        == Engine::Claude
            })
            .and_then(|id| super::resume::branch_point(config, id, text, later));
        let mut saved = self.to_saved();
        if let Some(list) = saved.get_mut("items").and_then(Value::as_array_mut) {
            list.truncate(at);
        }
        if fork.is_none() {
            saved["sessionId"] = Value::Null;
            saved["folder"] = Value::Null;
        }
        saved["fork"] = json!(fork);
        saved["created"] = now_ms().into();
        saved["updated"] = now_ms().into();
        let mut branch = Self::from_saved(&new_id(), &saved);
        let kept: HashSet<String> = branch
            .transcript
            .items
            .iter()
            .map(|i| i.id().to_owned())
            .collect();
        branch.transcript.images.retain(|id, _| kept.contains(id));
        branch.unsent.clear();
        branch.title = if at == 0 {
            // Named by what it asks.
            "New Chat".into()
        } else {
            format!("{} (branch)", self.title.trim_end_matches(" (branch)"))
        };
        Some(branch)
    }

    /// Not saved again: its file was deleted.
    pub fn mark_deleted(&mut self) {
        self.deleted = true;
        // Nor by a save still being written.
        *self.written.lock().unwrap_or_else(|e| e.into_inner()) = u64::MAX;
    }

    /// Whether Claude was cut off: the chat closed, or Claude Code ended, before the last turn did.
    pub fn cut_off(&self) -> bool {
        !self.busy
            && self
                .transcript
                .items
                .iter()
                .rev()
                .filter(|i| super::item_parent(i).is_none())
                .find(|i| {
                    !matches!(
                        i,
                        ChatItem::Notice { error: false, .. }
                            | ChatItem::Hook { .. }
                            | ChatItem::Other { .. }
                    )
                })
                .is_some_and(|i| !matches!(i, ChatItem::Result { .. } | ChatItem::Notice { .. }))
    }

    pub fn save(&mut self) {
        if let Some(save) = self.start_save() {
            save.write(self.to_saved());
        }
    }

    /// Saves as it is now, written in the background: a long chat takes a while to write, and Claude's work saves
    /// it again and again.
    fn save_soon(&mut self) {
        let Some(save) = self.start_save() else {
            return;
        };
        let items = self.transcript.items.clone();
        let mut saved = self.saved_without_items();
        std::thread::spawn(move || {
            saved["items"] = items.iter().map(ChatItem::to_json).collect();
            save.write(saved);
        });
    }

    fn start_save(&mut self) -> Option<Save> {
        if self.transcript.items.is_empty() || self.deleted {
            return None;
        }
        self.saved_at = Some(Instant::now());
        self.saves += 1;
        Some(Save {
            path: chats_dir().join(format!("{}.json", self.id)),
            number: self.saves,
            written: self.written.clone(),
        })
    }

    fn to_saved(&self) -> Value {
        let mut saved = self.saved_without_items();
        saved["items"] = self
            .transcript
            .items
            .iter()
            .map(ChatItem::to_json)
            .collect();
        saved
    }

    fn saved_without_items(&self) -> Value {
        json!({
            "id": self.id, "title": self.title, "created": self.created, "updated": self.updated,
            "sessionId": self.transcript.session_id,
            "fork": self.fork,
            "account": self.account,
            "folder": self.folder,
            "images": self.transcript.images,
        })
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

    /// Sends the process a message, in Claude Code's terms.
    fn write(&mut self, message: &Value) {
        let Some(p) = &mut self.process else {
            return;
        };
        let Some(adapter) = &mut p.adapter else {
            Self::write_line(p, message);
            return;
        };
        for event in adapter.sent(message) {
            match event {
                Event::ToProgram(m) => Self::write_line(p, &m),
                // Handled in its turn, as what the process says is.
                event => {
                    let _ = p.lines.unbounded_send(Line::Event(event));
                }
            }
        }
    }

    fn write_line(p: &mut Process, message: &Value) {
        let _ = writeln!(p.stdin, "{message}");
        let _ = p.stdin.flush();
    }

    /// What the process wrote: Claude Code's lines as they are, the others' translated.
    fn said(&mut self, line: Value, cx: &mut Context<Self>) {
        let Some(p) = &mut self.process else {
            return;
        };
        let run = p.run;
        let Some(adapter) = &mut p.adapter else {
            self.handle(line, cx);
            return;
        };
        for event in adapter.received(&line) {
            // One of them may have ended this process, and started another.
            if self.process.as_ref().is_some_and(|p| p.run != run) {
                return;
            }
            self.event(event, cx);
        }
    }

    fn event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::ToProgram(message) => {
                if let Some(p) = &mut self.process {
                    Self::write_line(p, &message);
                }
            }
            Event::Line(line) => self.handle(line, cx),
            Event::Snapshot(path, before) => self.edits.snapshot_as(&path, before),
            Event::Notice(error, text) => self.notice(error, text, cx),
            Event::Log(text) => crate::platform::output::log(cx, text),
            Event::Stop => self.stop(),
        }
    }

    /// Who answers in this chat: whose conversation it is, or (a new chat) who the settings say.
    pub fn engine(&self, cx: &App) -> Engine {
        match self.account.as_str() {
            Some(account) => Engine::of_account(account),
            None if self.transcript.session_id.is_some() => Engine::Claude,
            None => Engine::chosen(cx),
        }
    }

    fn request_id(&mut self) -> String {
        self.requests += 1;
        format!("cds-{:x}", self.requests)
    }

    /// The options with the folder Claude works in: the open one, or (going on with a conversation) the one it began
    /// in, with the open one beside it. Older versions of Claude Code find a conversation only from its own folder.
    fn placed(&mut self, options: &Options) -> Options {
        let open = options.cwd.clone().filter(|p| p.is_dir());
        if self.folder.is_none()
            && options.engine == Engine::Claude
            && let Some(id) = &self.transcript.session_id
        {
            let config = super::accounts::config_dir(&options.auth);
            self.folder = super::resume::conversation_folder(&config, id);
        }
        let began = self
            .folder
            .clone()
            .filter(|p| self.transcript.session_id.is_some() && p.is_dir());
        let cwd = began.or_else(|| open.clone()).unwrap_or_else(home);
        Options {
            add_dir: open.filter(|o| !super::edits::same(o, &cwd)),
            trusted: options.engine == Engine::Gemini && super::trusts_gemini(&cwd),
            cwd: Some(cwd),
            ..options.clone()
        }
    }

    /// Starts the engine's program for these options (again, if they changed), resuming the conversation.
    fn start(&mut self, options: &Options, cx: &mut Context<Self>) -> bool {
        let auth = match &options.auth {
            Ok(a) => a.clone(),
            Err(e) => {
                self.notice(true, e.clone(), cx);
                return false;
            }
        };
        // Claude Code keeps a conversation in its configuration folder: another folder does not have it.
        let account = Value::String(options.account.clone());
        if self.transcript.session_id.is_some()
            // A chat with no account named is one of Claude Code's (begun in a terminal, or saved by an old build).
            && if self.account.is_null() {
                options.engine != Engine::Claude
            } else {
                conversation_store(&self.account) != conversation_store(&account)
            }
        {
            self.transcript.session_id = None;
            self.fork = None;
            self.folder = None;
            let was = Engine::of_account(self.account.as_str().unwrap_or_default());
            let name = options.engine.name();
            self.notice(
                false,
                if was == options.engine {
                    format!("This chat now runs on another account: {name} goes on in a new conversation, with the messages above given to it as text.")
                } else {
                    format!("{name} answers from here on, in a new conversation, with the messages above given to it as text.")
                },
                cx,
            );
        }
        self.account = account;
        let options = &self.placed(options);
        if self
            .process
            .as_ref()
            .is_some_and(|p| p.fingerprint == *options)
        {
            return true;
        }
        self.stop();
        let program = options.engine.program();
        let cwd = options.cwd.clone().unwrap_or_else(home);
        let command = match options.engine {
            Engine::Claude => self.claude_command(options, auth),
            engine => other_command(engine, options, &cwd),
        };
        let mut command = match command {
            Ok(c) => c,
            Err(e) => {
                self.notice(true, e, cx);
                return false;
            }
        };
        self.folder = Some(cwd.clone());
        command
            .current_dir(&cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut secrets = HashMap::new();
        if let Some(server) = super::ui_control::server(cx) {
            command.env(super::ui_control::TOKEN_ENV, &server.token);
            secrets.insert(
                super::ui_control::TOKEN_ENV.to_owned(),
                server.token.clone(),
            );
        }
        let adapter = Adapter::new(
            options.engine,
            start_of(options, &cwd, self.transcript.session_id.clone(), secrets),
        );
        let mut child = match command.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.notice(true, format!("{program} could not start: {e}"), cx);
                return false;
            }
        };
        let (Some(stdin), Some(stdout), Some(mut stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            let _ = child.kill();
            self.notice(true, format!("{program} could not start: no pipes."), cx);
            return false;
        };
        let (tx, mut rx) = mpsc::unbounded::<Line>();
        let (said_all, last_words) = std::sync::mpsc::channel::<()>();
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
            // Why it ended is on its error output, read by the other thread. Not waited for long: a program it
            // started may still hold that open.
            let _ = last_words.recv_timeout(LAST_WORDS);
            let _ = out_tx.unbounded_send(Line::Exit);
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
            let _ = said_all.send(());
        });
        self.runs += 1;
        let run = self.runs;
        let reader = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Some(line) = rx.next().await {
                let ours = this.update(cx, |this, cx| {
                    // Handling a line may have started another process (a lost conversation's), while this one's
                    // end was already on its way.
                    if this.process.as_ref().is_none_or(|p| p.run != run) {
                        return false;
                    }
                    match line {
                        Line::Out(v) => this.said(v, cx),
                        Line::Event(e) => this.event(e, cx),
                        Line::Exit => this.exited(cx),
                    }
                    true
                });
                if !ours.unwrap_or(false) {
                    break;
                }
            }
        });
        self.process = Some(Process {
            child,
            stdin,
            adapter,
            lines: tx,
            fingerprint: options.clone(),
            run,
            _reader: reader,
        });
        if let Some(p) = &mut self.process
            && let Some(adapter) = &mut p.adapter
        {
            for event in adapter.begin() {
                if let Event::ToProgram(message) = event {
                    Self::write_line(p, &message);
                }
            }
        }
        if options.engine == Engine::Gemini
            && options.mcp_config.is_some()
            && super::gemini_distrusts(&cwd)
            && self.distrusted.as_ref() != Some(&cwd)
        {
            self.distrusted = Some(cwd.clone());
            self.notice(
                false,
                "Gemini CLI does not trust this folder, so it starts no MCP servers here: it has none of Studio's tools (the \
                 game's memory, cheats, labels). Run Chat: Trust This Folder for Gemini to give it them.",
                cx,
            );
            crate::platform::notifications::with_action(
                cx,
                "Gemini has none of Studio's tools in this folder: Gemini CLI does not trust it.",
                "Trust This Folder...",
                move |window, cx| super::trust_for_gemini(cwd.clone(), window, cx),
            );
        }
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

    fn claude_command(
        &self,
        options: &Options,
        auth: super::accounts::Auth,
    ) -> Result<Command, String> {
        let path = find_claude_cli(options.path.as_deref()).ok_or(
            "Claude Code is not installed (or not where the chat.claude.path setting says). Install it and sign in \
             with `claude auth login`, then send again.",
        )?;
        let mut command = Launch {
            program: path,
            args: Vec::new(),
        }
        .command();
        command
            .args(claude_args(
                options,
                self.transcript.session_id.as_deref(),
                self.fork.as_deref(),
            ))
            .env("CLAUDE_CODE_ENTRYPOINT", "code-designer")
            // The subscription login is used only when no key is in the environment.
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("ANTHROPIC_AUTH_TOKEN");
        match auth {
            super::accounts::Auth::ApiKey(key) => {
                command.env("ANTHROPIC_API_KEY", key);
            }
            super::accounts::Auth::Subscription(Some(dir)) => {
                command.env("CLAUDE_CONFIG_DIR", dir);
            }
            super::accounts::Auth::Subscription(None) => {}
        }
        Ok(command)
    }

    fn exited(&mut self, cx: &mut Context<Self>) {
        let Some(mut p) = self.process.take() else {
            return;
        };
        let code = exit_code(&mut p.child);
        self.waiting.clear();
        self.transcript.settle();
        // Older versions of Claude Code say so here only, not as a result.
        let lost = self.stderr.lock().is_ok_and(|e| is_lost(&e));
        if lost && self.transcript.session_id.is_some() {
            self.conversation_lost(cx);
            return;
        }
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
                    "{} stopped (exit code {code}).{}",
                    p.fingerprint.engine.program(),
                    if detail.is_empty() {
                        String::new()
                    } else {
                        format!("\n{detail}")
                    }
                ),
                cx,
            );
            self.set_busy(false, cx);
            self.save();
            self.next_in_queue(cx);
        }
    }

    /// Claude Code no longer has the conversation this chat resumes (it keeps them by account, and removes old ones):
    /// the chat goes on in a new one, given the messages so far as text. A message that was on its way goes again.
    fn conversation_lost(&mut self, cx: &mut Context<Self>) {
        let engine = self.engine(cx);
        self.stop();
        self.transcript.session_id = None;
        self.fork = None;
        self.folder = None;
        if super::resume::has_answer(&self.transcript.items) {
            self.notice(
                false,
                format!(
                    "{} no longer has this chat's conversation: {} goes on in a new one, with the messages above given to it as text.",
                    engine.program(),
                    engine.name()
                ),
                cx,
            );
        }
        let was_busy = std::mem::take(&mut self.busy);
        if let Some((id, text, options)) = self.delivered.take().filter(|_| was_busy) {
            self.deliver(id, text, options, cx);
        }
        self.save();
        cx.emit(Changed);
        cx.notify();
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
        self.interrupted &= !changed;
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
                self.conversation_lost(cx);
                return;
            }
            _ => {}
        }
        let mut line = line;
        if line.get("type").and_then(Value::as_str) == Some("result")
            && std::mem::take(&mut self.interrupted)
        {
            stopped_by_user(&mut line, self.engine(cx));
        }
        let resumed = self.transcript.session_id.clone();
        self.transcript.ingest(&line);
        if self.transcript.session_id != resumed {
            // The branch has its own conversation now.
            self.fork = None;
        }
        // The next words of a text, many times a second, end no tool call: nothing to look through the chat for.
        let words = line["event"]["type"] == "content_block_delta";
        if !words {
            self.track_edits();
            self.track_patches(cx);
            self.log_agents(cx);
        }
        let kind = |k: &str| line.get(k).and_then(Value::as_str);
        // Now the conversation can be gone on with: kept at once, not only when the turn ends.
        if kind("type") == Some("system") && kind("subtype") == Some("init")
            || self.saved_at.is_none_or(|t| t.elapsed() > SAVE_EVERY)
        {
            self.save_soon();
        }
        if kind("type") == Some("result") {
            self.updated = now_ms();
            self.busy = false;
            self.delivered = None;
            self.save_soon();
            self.next_in_queue(cx);
            // The turn is over: what shows AI activity goes back (unless a queued message started another).
            cx.refresh_windows();
        }
        if words {
            self.tell_soon(cx);
            return;
        }
        cx.emit(Changed);
        cx.notify();
    }

    /// Shows what was written since a moment ago, all at once: each telling draws the window, and Claude's words
    /// come faster than that is worth.
    fn tell_soon(&mut self, cx: &mut Context<Self>) {
        if self.telling.is_some() {
            return;
        }
        self.telling = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOLD_EVERY).await;
            let _ = this.update(cx, |this, cx| {
                this.telling = None;
                cx.emit(Changed);
                cx.notify();
            });
        }));
    }

    fn cwd(&self) -> Option<std::path::PathBuf> {
        self.process
            .as_ref()
            .and_then(|p| p.fingerprint.cwd.clone())
    }

    /// The folder Claude works in, when it is a project and not merely the user's own folder.
    pub fn project(&self) -> Option<PathBuf> {
        self.cwd().filter(|c| !super::edits::same(c, &home()))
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
        let call = input
            .get("tool_use_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(call) = call {
            if patches::tells(&tool) {
                self.patches.insert(call, None);
            } else if let Some(place) = patches::place(&tool, &tool_input, cx) {
                cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                    let before = patches::read(&place, cx).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(before) = before {
                            this.patches.insert(call, Some((place, before)));
                        }
                        this.keep_state(request_id, tool, cx);
                    });
                })
                .detach();
                return;
            }
        }
        self.keep_state(request_id, tool, cx);
    }

    /// Keeps the game's state before the turn's first change to it; then the tool may run.
    fn keep_state(&mut self, request_id: String, tool: String, cx: &mut Context<Self>) {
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

    /// Writes to the game that ran: each gets a card with what it changed.
    fn track_patches(&mut self, cx: &mut Context<Self>) {
        if self.patches.is_empty() {
            return;
        }
        let ended: Vec<(String, bool, String)> = self
            .transcript
            .items
            .iter()
            .rev()
            .filter_map(|i| match i {
                ChatItem::Tool {
                    id, status, result, ..
                } if *status != ToolStatus::Running && self.patches.contains_key(id) => Some((
                    id.clone(),
                    *status == ToolStatus::Done,
                    result.clone().unwrap_or_default(),
                )),
                _ => None,
            })
            .collect();
        for (call, ran, result) in ended {
            let before = self.patches.remove(&call).flatten();
            if !ran {
                continue;
            }
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let (place, before, after) = match before {
                    Some((place, before)) => {
                        let after = patches::read(&place, cx).await?;
                        (place, before, after)
                    }
                    None => patches::told(&result)?,
                };
                let value = patches::record(place, before, after, cx).await?;
                this.update(cx, |this, cx| this.put_patch(&call, value, cx))
                    .ok()
            })
            .detach();
        }
    }

    fn put_patch(&mut self, call: &str, mut value: Value, cx: &mut Context<Self>) {
        let id = format!("patch:{call}");
        value["id"] = id.clone().into();
        self.transcript
            .put_after(call, ChatItem::Other { id, value });
        self.save();
        cx.emit(Changed);
        cx.notify();
    }

    /// Puts back what a patch changed, or (undone) applies it again. Memory something else wrote since is left as it
    /// is unless `force`.
    pub fn switch_patch(&mut self, id: &str, force: bool, cx: &mut Context<Self>) {
        let Some(ChatItem::Other { value, .. }) = self.transcript.get(id).cloned() else {
            return;
        };
        let bytes = |k: &str| value.get(k)?.as_str().and_then(patches::bytes_of);
        let (Some(before), Some(after), Some(address), Some(space)) = (
            bytes("before"),
            bytes("after"),
            value.get("address").and_then(Value::as_u64),
            value.get("space").and_then(Value::as_str),
        ) else {
            return;
        };
        let place = patches::Place {
            space: space.to_owned(),
            address,
            length: before.len(),
        };
        let undone = value.get("undone").and_then(Value::as_bool) == Some(true);
        let (expected, want) = if undone {
            (before, after)
        } else {
            (after, before)
        };
        let game = value.get("game").and_then(Value::as_str);
        if game.is_some() && patches::game(cx).as_deref() != game {
            let game = game.unwrap_or_default();
            crate::platform::notifications::info(
                cx,
                format!("This patch is for {game}, which is not running."),
            );
            return;
        }
        let id = id.to_owned();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let done = patches::put(&place, &expected, want, force, cx).await;
            let _ = this.update(cx, |this, cx| match done {
                Ok(()) => {
                    let Some(ChatItem::Other { mut value, .. }) = this.transcript.get(&id).cloned()
                    else {
                        return;
                    };
                    value["undone"] = json!(!undone);
                    this.transcript.upsert(ChatItem::Other { id, value });
                    this.save();
                    cx.emit(Changed);
                    cx.notify();
                }
                Err(patches::Problem::Changed) => {
                    let weak = cx.entity().downgrade();
                    crate::platform::notifications::with_action(
                        cx,
                        format!(
                            "{:08X} was changed again since, so it was left as it is.",
                            place.address
                        ),
                        "Write It Anyway",
                        move |_, cx| {
                            let _ = weak.update(cx, |this, cx| this.switch_patch(&id, true, cx));
                        },
                    );
                }
                Err(patches::Problem::Other(e)) => {
                    crate::platform::notifications::info(cx, format!("Not changed: {e}"))
                }
            });
        })
        .detach();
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
                let in_project = self
                    .project()
                    .is_some_and(|p| super::allowed::has(&tool, &input, &p));
                if in_project || self.always_allow.contains(&permission_key(&tool, &input)) {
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
            if decision == Decision::Project
                && let Some(project) = self.project()
                && let Some(key) = super::allowed::key(&tool_name, &input, &project)
            {
                super::allowed::add(key, &project);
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
        self.updated = now_ms();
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
        // What Studio has now goes with the message, for Claude only (the chat shows what was typed). Claude Code's
        // own commands take what follows them as their argument, so they go as typed.
        let text = if text.trim().is_empty() || is_builtin_command(&text, options.engine) {
            text
        } else {
            let mut parts = Vec::new();
            // A chat whose conversation is gone: Claude reads it as text.
            if self.transcript.session_id.is_none() {
                let before = self.transcript.items.iter().position(|i| i.id() == item_id);
                let earlier = &self.transcript.items[..before.unwrap_or(0)];
                parts.extend(super::resume::recap(earlier, super::resume::RECAP_CHARS));
            }
            parts.push(text);
            let mut context: Vec<String> = studio_context(cx).into_iter().collect();
            if let Some(open) = self
                .process
                .as_ref()
                .and_then(|p| p.fingerprint.add_dir.as_ref())
            {
                context.push(format!(
                    "Folder open in Studio now: {} (this conversation began in another, which is still the working \
                     directory)",
                    open.display()
                ));
            }
            if !context.is_empty() {
                parts.push(format!(
                    "<studio-context>\n{}\n</studio-context>",
                    context.join("\n")
                ));
            }
            parts.join("\n\n")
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
        self.save();
    }

    pub fn interrupt(&mut self) {
        if self.process.is_some() && self.busy {
            let id = self.request_id();
            self.interrupted = true;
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
    /// For the rest of the chat.
    Always,
    /// In every chat in this folder.
    Project,
    Deny,
}

/// What Studio has now (`platform::ai_tools::context`), when chat.studioContext is on.
fn studio_context(cx: &App) -> Option<String> {
    if !crate::platform::configuration::get_bool(cx, "chat.studioContext") {
        return None;
    }
    crate::platform::ai_tools::context(cx)
}

/// The exit code of a process that closed its output. One that lingers is ended, so the window never waits for it.
fn exit_code(child: &mut Child) -> Option<i32> {
    for _ in 0..20 {
        match child.try_wait() {
            Ok(Some(status)) => return status.code(),
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    child.wait().ok().and_then(|s| s.code())
}

/// The engine's own commands, which take what follows as their argument.
fn is_builtin_command(text: &str, engine: Engine) -> bool {
    match text.split_whitespace().next() {
        Some("/compact") => true,
        Some("/clear" | "/context" | "/cost" | "/usage") => engine == Engine::Claude,
        _ => false,
    }
}

/// What Claude Code says when the conversation to resume is gone.
pub const NO_CONVERSATION: &str = "No conversation found";

/// What it says when the message to branch at is not in it (compacted away).
const NO_MESSAGE: &str = "No message found with message.uuid";

fn is_lost(error: &str) -> bool {
    error.contains(NO_CONVERSATION) || error.contains(NO_MESSAGE)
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
            .any(is_lost)
}

#[cfg(test)]
mod tests {
    /// Claude's words come many times a second; what they add is shown together.
    #[gpui_kit::test]
    fn words_that_come_together_are_shown_together(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::AppContext;
        let session = cx.update(|cx| {
            cx.new(|_| {
                let mut s = ChatSession::new("words-test".into());
                s.mark_deleted();
                s
            })
        });
        let told = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = told.clone();
        cx.update(|cx| {
            cx.observe(&session, move |_, _| count.set(count.get() + 1))
                .detach();
        });
        let event = |event: Value| json!({ "type": "stream_event", "event": event });
        let delta = |text: &str| {
            event(
                json!({ "type": "content_block_delta", "index": 0, "delta": { "type": "text_delta", "text": text } }),
            )
        };
        session.update(cx, |s, cx| {
            s.handle(
                event(json!({ "type": "message_start", "message": { "id": "m" } })),
                cx,
            );
            for word in ["one ", "two ", "three"] {
                s.handle(delta(word), cx);
            }
        });
        cx.run_until_parked();
        let before = told.get();
        cx.executor().advance_clock(TOLD_EVERY);
        cx.run_until_parked();
        assert_eq!(told.get(), before + 1);
        session.read_with(cx, |s, _| {
            assert!(
                matches!(s.transcript.items.as_slice(), [ChatItem::Text { text, .. }] if text == "one two three")
            );
        });
    }

    #[test]
    fn an_older_save_does_not_take_the_place_of_a_later_one() {
        let path = std::env::temp_dir().join(format!("cds-save-{}.json", std::process::id()));
        let written = Arc::new(Mutex::new(0));
        let save = |number| super::Save {
            path: path.clone(),
            number,
            written: written.clone(),
        };
        let (first, second) = (save(1), save(2));
        second.write(json!("later"));
        first.write(json!("older"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "\"later\"");
        // Deleted while one was still being written.
        std::fs::remove_file(&path).unwrap();
        *written.lock().unwrap() = u64::MAX;
        save(3).write(json!("again"));
        assert!(!path.exists());
    }

    use super::*;

    #[test]
    fn a_turn_the_user_stopped_is_not_an_error() {
        let mut t = Transcript::default();
        let mut line = json!({"type": "result", "is_error": true, "subtype": "error_during_execution",
            "errors": ["[ede_diagnostic] result_type=user"]});
        stopped_by_user(&mut line, Engine::Claude);
        t.ingest(&line);
        assert!(
            matches!(t.items.last(), Some(ChatItem::Result { text: Some(x), .. }) if is_stopped(x))
        );
        // One that ended well just before stays as it is.
        let mut line = json!({"type": "result", "is_error": false, "result": "done"});
        stopped_by_user(&mut line, Engine::Claude);
        assert_eq!(line["result"], "done");
    }

    #[test]
    fn starts_claude_code_as_the_web_build_does() {
        let options = Options {
            model: "opus".into(),
            effort: "default".into(),
            permission_mode: "plan".into(),
            ..Default::default()
        };
        let args = claude_args(&options, Some("s1"), None);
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
            !claude_args(&ask, None, None)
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
    fn a_chat_cut_off_comes_back_ready_to_go_on() {
        let saved = |items: Value| {
            json!({ "id": "abcd-1234", "title": "Pad", "sessionId": "s1", "folder": "/w/game",
                    "images": { "u2": ["a.png"] }, "items": items })
        };
        // Studio closed while a tool ran, with a message waiting.
        let chat = ChatSession::from_saved(
            "abcd-1234",
            &saved(json!([
                { "kind": "user", "id": "u1", "text": "Find it" },
                { "kind": "tool", "id": "t1", "name": "Bash", "input": {}, "status": "running" },
                { "kind": "user", "id": "u2", "text": "and patch it", "queued": true },
            ])),
        );
        assert!(chat.cut_off());
        assert!(matches!(
            chat.transcript.get("t1"),
            Some(ChatItem::Tool {
                status: ToolStatus::Error,
                ..
            })
        ));
        assert_eq!(
            chat.transcript.items.len(),
            2,
            "the waiting message was not sent"
        );
        assert_eq!(chat.unsent, [("and patch it".into(), vec!["a.png".into()])]);
        // What it goes on with is kept when it is saved again.
        let again = chat.to_saved();
        assert_eq!(
            (&again["sessionId"], &again["folder"]),
            (&json!("s1"), &json!("/w/game"))
        );
        // A turn that ended was not cut off, whatever cards follow it.
        let chat = ChatSession::from_saved(
            "abcd-1234",
            &saved(json!([
                { "kind": "user", "id": "u1", "text": "Find it" },
                { "kind": "result", "id": "r1", "isError": false },
                { "kind": "edits", "id": "edits:u1", "files": [] },
            ])),
        );
        assert!(!chat.cut_off());
        assert!(!ChatSession::new("abcd-1234".into()).cut_off());
    }

    #[test]
    fn a_conversation_goes_on_in_the_folder_it_began_in() {
        let began = std::env::temp_dir();
        let open = std::env::current_dir().unwrap();
        let options = Options {
            cwd: Some(open.clone()),
            ..Default::default()
        };
        let mut chat = ChatSession::new("abcd-1234".into());
        chat.folder = Some(began.clone());
        // A new conversation begins in the open folder.
        let placed = chat.placed(&options);
        assert_eq!((placed.cwd, placed.add_dir), (Some(open.clone()), None));
        // An old one goes on where it began, with the open folder beside it.
        chat.transcript.session_id = Some("s1".into());
        let placed = chat.placed(&options);
        assert_eq!(placed.cwd, Some(began.clone()));
        assert_eq!(placed.add_dir, Some(open.clone()));
        assert!(
            claude_args(&placed, Some("s1"), None)
                .windows(2)
                .any(|w| w[0] == "--add-dir" && Path::new(&w[1]) == open)
        );
        // Its folder is gone: the open one.
        chat.folder = Some(began.join("no-such-folder"));
        assert_eq!(chat.placed(&options).cwd, Some(open));
    }

    #[test]
    fn accounts_that_share_a_folder_share_conversations() {
        let store = |a: Value| conversation_store(&a).map(str::to_owned);
        assert_eq!(store(json!("subscription")), store(json!("apiKey")));
        assert_eq!(store(Value::Null), store(json!("apiKey")));
        assert_ne!(store(json!("claude:a1")), store(json!("subscription")));
        // Another engine has none of Claude Code's conversations.
        assert_ne!(store(json!("chatgpt")), store(json!("subscription")));
        assert_ne!(store(json!("chatgpt")), store(json!("gemini")));
        // The web build saves an added account's id alone.
        assert_eq!(store(json!("claude:a1")), store(json!("a1")));
    }

    #[test]
    fn always_allows_a_command_exactly_and_other_tools_by_name() {
        assert_eq!(
            permission_key("Bash", &json!({"command": "npm test"})),
            "Bash:npm test"
        );
        assert_ne!(
            permission_key(
                "Bash",
                &json!({"command": "npm test", "dangerouslyDisableSandbox": true})
            ),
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

    #[test]
    fn a_branch_holds_what_came_before_the_message() {
        let mut chat = ChatSession::new(new_id());
        chat.title = "Jump".into();
        chat.transcript.session_id = Some("s1".into());
        let user = |id: &str, text: &str| json!({"kind": "user", "id": id, "text": text});
        let items = [
            user("u1", "Find it"),
            json!({"kind": "text", "id": "x1", "text": "There."}),
            user("u2", "Change it"),
        ];
        for i in items {
            chat.transcript.upsert(ChatItem::from_json(&i).unwrap());
        }
        let config = Path::new("no-such-folder");
        let branch = chat.branched("u2", config).unwrap();
        let ids: Vec<_> = branch.transcript.items.iter().map(|i| i.id()).collect();
        assert_eq!(ids, ["u1", "x1"]);
        assert_eq!(branch.title, "Jump (branch)");
        assert_ne!(branch.id, chat.id);
        // No conversation of Claude Code's to copy: Claude is told what was said instead.
        assert!(branch.transcript.session_id.is_none() && branch.fork.is_none());
        assert_eq!(chat.transcript.items.len(), 3, "this one stays");
        assert_eq!(chat.branched("u1", config).unwrap().title, "New Chat");
        assert!(chat.branched("x1", config).is_none());

        let args = claude_args(&Options::default(), Some("s1"), Some("m1"));
        let at = args.iter().position(|a| a == "--resume").unwrap();
        assert_eq!(
            args[at..at + 5],
            [
                "--resume",
                "s1",
                "--fork-session",
                "--resume-session-at",
                "m1"
            ]
        );
        assert!(is_lost("No message found with message.uuid of: m1"));
    }
}
