//! Who answers in the chat: Claude (Claude Code), ChatGPT (OpenAI's Codex CLI) or Gemini (Gemini CLI), each run as a
//! process of its own with the user's own sign-in. The chat speaks Claude Code's stream-json. The other two speak a
//! protocol of their own (JSON-RPC, a message a line), so an adapter stands between: what the chat sends becomes
//! their requests (`Adapter::sent`), and what they say becomes the lines Claude Code would have written
//! (`Adapter::received`). The transcript, the approvals, Keep / Undo and the patch cards are the same for all three.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use gpui_kit::App;
use serde_json::{Value, json};

use super::{codex::Codex, gemini::Gemini};
use crate::platform::configuration;

/// The setting that says who answers.
pub const SETTING: &str = "chat.engine";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Engine {
    #[default]
    Claude,
    ChatGpt,
    Gemini,
}

impl Engine {
    pub const ALL: [Engine; 3] = [Engine::Claude, Engine::ChatGpt, Engine::Gemini];

    /// What the setting holds.
    pub fn id(self) -> &'static str {
        match self {
            Engine::Claude => "claude",
            Engine::ChatGpt => "chatgpt",
            Engine::Gemini => "gemini",
        }
    }

    pub fn from_id(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|e| e.id() == id)
            .unwrap_or_default()
    }

    /// The one the settings say.
    pub fn chosen(cx: &App) -> Self {
        Self::from_id(&configuration::get_string(cx, SETTING))
    }

    /// What it is called in the chat.
    pub fn name(self) -> &'static str {
        match self {
            Engine::Claude => "Claude",
            Engine::ChatGpt => "ChatGPT",
            Engine::Gemini => "Gemini",
        }
    }

    /// The program that runs it.
    pub fn program(self) -> &'static str {
        match self {
            Engine::Claude => "Claude Code",
            Engine::ChatGpt => "Codex",
            Engine::Gemini => "Gemini CLI",
        }
    }

    /// Whose conversation a saved chat's account is: Claude's accounts are `subscription`, `apiKey` and those added.
    pub fn of_account(account: &str) -> Self {
        match account {
            "chatgpt" => Engine::ChatGpt,
            "gemini" => Engine::Gemini,
            _ => Engine::Claude,
        }
    }

    pub fn model_key(self) -> &'static str {
        match self {
            Engine::Claude => "chat.claude.model",
            Engine::ChatGpt => "chat.chatgpt.model",
            Engine::Gemini => "chat.gemini.model",
        }
    }

    /// Gemini CLI has no such choice.
    pub fn effort_key(self) -> Option<&'static str> {
        match self {
            Engine::Claude => Some("chat.claude.effort"),
            Engine::ChatGpt => Some("chat.chatgpt.effort"),
            Engine::Gemini => None,
        }
    }

    pub fn path_key(self) -> &'static str {
        match self {
            Engine::Claude => "chat.claude.path",
            Engine::ChatGpt => "chat.chatgpt.path",
            Engine::Gemini => "chat.gemini.path",
        }
    }

    pub fn package(self) -> &'static str {
        match self {
            Engine::Claude => "@anthropic-ai/claude-code",
            Engine::ChatGpt => "@openai/codex",
            Engine::Gemini => "@google/gemini-cli",
        }
    }
}

/// How a program is started: Gemini CLI is a script, which Node.js runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    pub program: PathBuf,
    /// What comes before our own arguments.
    pub args: Vec<String>,
}

impl Launch {
    pub fn of(program: PathBuf) -> Self {
        Self {
            program,
            args: Vec::new(),
        }
    }

    /// The version it says it is ("2.1.289 (Claude Code)", "codex-cli 0.180.0", "0.74.1").
    pub fn version(&self) -> Option<String> {
        let said = self
            .command()
            .arg("--version")
            .env("GEMINI_CLI_NO_RELAUNCH", "true")
            .output()
            .ok()?;
        version_in(&String::from_utf8_lossy(&said.stdout))
    }

    pub fn command(&self) -> std::process::Command {
        let mut c = std::process::Command::new(&self.program);
        c.args(&self.args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        c
    }

    /// What a person sees: the script, not the Node.js that runs it.
    pub fn shown(&self) -> String {
        match self.args.first() {
            Some(script) => script.clone(),
            None => self.program.display().to_string(),
        }
    }
}

fn version_in(said: &str) -> Option<String> {
    said.split_whitespace()
        .find(|w| w.starts_with(|c: char| c.is_ascii_digit()) && w.contains('.'))
        .map(str::to_owned)
}

/// The folders programs are looked for in: PATH's, then npm's own (which may not be on it).
fn folders() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        out.push(PathBuf::from(appdata).join("npm"));
    }
    out
}

fn exe(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// Where Codex or Gemini CLI is: the path set, else on PATH and where npm puts it.
pub fn find(engine: Engine, explicit: Option<&Path>) -> Option<Launch> {
    find_in(engine, explicit, &folders())
}

fn find_in(engine: Engine, explicit: Option<&Path>, folders: &[PathBuf]) -> Option<Launch> {
    if let Some(path) = explicit {
        if !path.is_file() {
            return None;
        }
        // npm's shims (`codex.cmd`, `gemini.cmd`, `gemini`) stand beside the package they start.
        let is_program = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if !is_program
            && let Some(found) = path.parent().and_then(|d| installed(engine, d, folders))
        {
            return Some(found);
        }
        if path.extension().is_some_and(|e| e == "js") {
            return with_node(path.to_owned(), folders);
        }
        return Some(Launch::of(path.to_owned()));
    }
    let name = exe(match engine {
        Engine::Claude => "claude",
        Engine::ChatGpt => "codex",
        Engine::Gemini => "gemini",
    });
    folders.iter().find_map(|dir| {
        if let Some(found) = installed(engine, dir, folders) {
            return Some(found);
        }
        let program = dir.join(&name);
        program.is_file().then(|| Launch::of(program))
    })
}

/// The path with the system's separators only: it is shown, and `start` of cmd takes it.
fn native(path: &Path) -> PathBuf {
    path.components().collect()
}

/// A program npm installed with its shims in `dir`.
fn installed(engine: Engine, dir: &Path, folders: &[PathBuf]) -> Option<Launch> {
    // Windows keeps the packages beside the shims, the others in `lib`.
    let package = [dir.join("node_modules"), dir.join("../lib/node_modules")]
        .into_iter()
        .map(|m| native(&m.join(engine.package())))
        .find(|p| p.is_dir())?;
    match engine {
        Engine::Claude => None,
        Engine::Gemini => {
            let script = package.join("bundle").join("gemini.js");
            script.is_file().then(|| with_node(script, folders))?
        }
        Engine::ChatGpt => {
            // The program itself is in a package for the system, inside Codex's own or beside it.
            let program = exe("codex");
            [package.join("node_modules/@openai"), package.join("..")]
                .iter()
                .filter_map(|scope| std::fs::read_dir(scope).ok())
                .flatten()
                .flatten()
                .map(|e| e.path())
                .chain([package.clone()])
                .filter_map(|p| std::fs::read_dir(p.join("vendor")).ok())
                .flatten()
                .flatten()
                .map(|triple| triple.path().join("bin").join(&program))
                .find(|p| p.is_file())
                .map(|program| Launch::of(native(&program)))
        }
    }
}

fn with_node(script: PathBuf, folders: &[PathBuf]) -> Option<Launch> {
    let node = exe("node");
    folders
        .iter()
        .map(|d| d.join(&node))
        .find(|p| p.is_file())
        .map(|program| Launch {
            program,
            args: vec![script.display().to_string()],
        })
}

/// An MCP server Studio adds to the chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    /// The variables it reads from the environment (Studio's token).
    pub env: Vec<String>,
}

/// The servers of a `--mcp-config` (what `app_servers` makes for Claude Code).
pub fn servers(config: Option<&str>) -> Vec<Server> {
    let config: Value = config
        .and_then(|c| serde_json::from_str(c).ok())
        .unwrap_or_default();
    config["mcpServers"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, s)| {
            Some(Server {
                name: name.clone(),
                command: s["command"].as_str()?.to_owned(),
                args: strings(&s["args"]),
                env: s["env"]
                    .as_object()
                    .map(|e| e.keys().cloned().collect())
                    .unwrap_or_default(),
            })
        })
        .collect()
}

pub fn strings(list: &Value) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

pub fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_owned()
}

/// What a conversation is started with.
#[derive(Clone, Debug, Default)]
pub struct Start {
    pub cwd: PathBuf,
    /// Another folder it may work in.
    pub add_dir: Option<PathBuf>,
    /// Empty: its own choice.
    pub model: String,
    pub effort: String,
    /// ask, acceptEdits, auto or plan.
    pub mode: String,
    pub servers: Vec<Server>,
    /// Tools that only look (`mcp__<server>__<tool>`): used without asking.
    pub allowed: Vec<String>,
    /// The values of the servers' variables.
    pub secrets: HashMap<String, String>,
    /// The conversation to go on with.
    pub resume: Option<String>,
    /// How replies show in the chat, for it to write them so.
    pub instructions: String,
    /// Its program starts MCP servers in this folder (Gemini CLI does only in one it trusts).
    pub trusted: bool,
}

/// What a file held before an edit.
#[derive(Clone, Debug, PartialEq)]
pub enum Before {
    Missing,
    Was(Vec<u8>),
    /// It cannot be told.
    Unknown,
}

/// What an adapter wants done.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A message for the program.
    ToProgram(Value),
    /// A line as Claude Code would have written it, for the chat.
    Line(Value),
    /// A file is about to change, or just did: what to put back on Undo.
    Snapshot(PathBuf, Before),
    /// Said in the chat (true: as a problem).
    Notice(bool, String),
    /// Something for Output.
    Log(String),
    /// The program is of no more use as it runs (not signed in): the next message starts it again.
    Stop,
}

pub enum Adapter {
    ChatGpt(Box<Codex>),
    Gemini(Box<Gemini>),
}

impl Adapter {
    /// None for Claude Code, which needs none.
    pub fn new(engine: Engine, start: Start) -> Option<Self> {
        match engine {
            Engine::Claude => None,
            Engine::ChatGpt => Some(Adapter::ChatGpt(Box::new(Codex::new(start)))),
            Engine::Gemini => Some(Adapter::Gemini(Box::new(Gemini::new(start)))),
        }
    }

    /// What the program is told first.
    pub fn begin(&mut self) -> Vec<Event> {
        match self {
            Adapter::ChatGpt(a) => a.begin(),
            Adapter::Gemini(a) => a.begin(),
        }
    }

    /// The program said this.
    pub fn received(&mut self, message: &Value) -> Vec<Event> {
        match self {
            Adapter::ChatGpt(a) => a.received(message),
            Adapter::Gemini(a) => a.received(message),
        }
    }

    /// The chat sent this, as it would to Claude Code.
    pub fn sent(&mut self, message: &Value) -> Vec<Event> {
        match self {
            Adapter::ChatGpt(a) => a.sent(message),
            Adapter::Gemini(a) => a.sent(message),
        }
    }
}

// ── What the chat sends, read ───────────────────────────────────────────────

/// A message of the chat's.
#[derive(Debug, PartialEq)]
pub enum Sent {
    /// What the user wrote, and its pictures (media type, base64).
    User(String, Vec<(String, String)>),
    Interrupt,
    /// `initialize`, and its request's id: answered with the models.
    Initialize(String),
    /// Another question of the chat's, which only Claude Code answers.
    Question(String),
    /// The answer to a request of ours.
    Answer(String, Value),
    Other,
}

pub fn read_sent(message: &Value) -> Sent {
    let id = text(message, "request_id");
    match message["type"].as_str() {
        Some("user") => {
            let content = &message["message"]["content"];
            if let Some(plain) = content.as_str() {
                return Sent::User(plain.to_owned(), Vec::new());
            }
            let (mut words, mut pictures) = (String::new(), Vec::new());
            for block in content.as_array().into_iter().flatten() {
                match block["type"].as_str() {
                    Some("text") => words.push_str(block["text"].as_str().unwrap_or_default()),
                    Some("image") => {
                        let source = &block["source"];
                        pictures.push((text(source, "media_type"), text(source, "data")));
                    }
                    _ => {}
                }
            }
            Sent::User(words, pictures)
        }
        Some("control_request") => match message["request"]["subtype"].as_str() {
            Some("interrupt") => Sent::Interrupt,
            Some("initialize") => Sent::Initialize(id),
            _ => Sent::Question(id),
        },
        Some("control_response") => {
            let r = &message["response"];
            Sent::Answer(text(r, "request_id"), r["response"].clone())
        }
        _ => Sent::Other,
    }
}

// ── What Claude Code would have written ─────────────────────────────────────

pub fn line_init(session: &str, model: &str, servers: &[(String, String)]) -> Event {
    let servers: Vec<Value> = servers
        .iter()
        .map(|(name, status)| json!({ "name": name, "status": status }))
        .collect();
    let mut line = json!({ "type": "system", "subtype": "init", "session_id": session, "mcp_servers": servers });
    if !model.is_empty() {
        line["model"] = model.into();
    }
    Event::Line(line)
}

/// The answer to `initialize` (the models, the commands).
pub fn line_capabilities(request: &str, answer: Value) -> Event {
    Event::Line(json!({ "type": "control_response",
        "response": { "subtype": "success", "request_id": request, "response": answer } }))
}

pub fn line_refused(request: &str, error: String) -> Event {
    Event::Line(json!({ "type": "control_response",
        "response": { "subtype": "error", "request_id": request, "error": error } }))
}

fn stream(parent: Option<&str>, event: Value) -> Event {
    Event::Line(json!({ "type": "stream_event", "parent_tool_use_id": parent, "event": event }))
}

/// Part `index` of message `id`, as its whole text is so far.
pub fn line_text(
    id: &str,
    index: u64,
    thinking: bool,
    words: &str,
    parent: Option<&str>,
) -> [Event; 2] {
    let block = if thinking {
        json!({ "type": "thinking", "thinking": words })
    } else {
        json!({ "type": "text", "text": words })
    };
    [
        stream(
            parent,
            json!({ "type": "message_start", "message": { "id": id } }),
        ),
        stream(
            parent,
            json!({ "type": "content_block_start", "index": index, "content_block": block }),
        ),
    ]
}

/// More of part `index` of message `id`.
pub fn line_more(
    id: &str,
    index: u64,
    thinking: bool,
    words: &str,
    parent: Option<&str>,
) -> [Event; 2] {
    let delta = if thinking {
        json!({ "type": "thinking_delta", "thinking": words })
    } else {
        json!({ "type": "text_delta", "text": words })
    };
    [
        stream(
            parent,
            json!({ "type": "message_start", "message": { "id": id } }),
        ),
        stream(
            parent,
            json!({ "type": "content_block_delta", "index": index, "delta": delta }),
        ),
    ]
}

pub fn line_tool(id: &str, name: &str, input: Value, parent: Option<&str>) -> Event {
    Event::Line(json!({ "type": "assistant", "parent_tool_use_id": parent,
        "message": { "id": format!("m-{id}"), "role": "assistant",
            "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } }))
}

pub fn line_tool_result(id: &str, content: Value, failed: bool, parent: Option<&str>) -> Event {
    Event::Line(json!({ "type": "user", "parent_tool_use_id": parent,
        "message": { "role": "user",
            "content": [{ "type": "tool_result", "tool_use_id": id, "content": content, "is_error": failed }] } }))
}

/// How much the context holds.
pub fn line_context(used: u64) -> Event {
    Event::Line(
        json!({ "type": "assistant", "message": { "content": [], "usage": { "input_tokens": used } } }),
    )
}

/// The tokens of a turn: `input` holds the cached ones too.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Used {
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    pub window: Option<u64>,
}

/// The end of a turn: why it failed, or None.
pub fn line_result(error: Option<&str>, used: Used, took_ms: Option<u64>) -> Event {
    let mut line = json!({ "type": "result", "is_error": error.is_some(), "result": error, "duration_ms": took_ms });
    if used.input + used.output > 0 {
        line["usage"] = json!({ "input_tokens": used.input.saturating_sub(used.cached),
            "cache_read_input_tokens": used.cached, "output_tokens": used.output });
    }
    if let Some(window) = used.window {
        line["modelUsage"] = json!({ "model": { "contextWindow": window } });
    }
    Event::Line(line)
}

/// The end of a turn that could not go on with its conversation: the chat begins a new one.
pub fn line_lost(session: &str) -> Event {
    Event::Line(json!({ "type": "result", "is_error": true,
        "errors": [format!("{}: {session}", super::session::NO_CONVERSATION)] }))
}

// ── Approvals ───────────────────────────────────────────────────────────────

/// A call that waits for the user.
#[derive(Clone, Debug)]
pub struct Call {
    pub tool: String,
    pub input: Value,
    /// Its id in the transcript.
    pub id: Option<String>,
}

struct Waiting<K> {
    rpc: Value,
    kind: K,
    /// The approvals shown for it (one for each file it changes) that have no answer yet.
    left: Vec<(String, Call)>,
}

/// A request with its answers in: its id, its kind, and the answer (None: declined).
type Answered<K> = (Value, K, Option<Value>);

/// The program's requests that wait for the user's answer. `K` is what the adapter needs to answer each.
pub struct Asks<K> {
    count: u64,
    waiting: Vec<Waiting<K>>,
}

impl<K> Default for Asks<K> {
    fn default() -> Self {
        Self {
            count: 0,
            waiting: Vec::new(),
        }
    }
}

fn can_use_tool(id: &str, call: &Call) -> Event {
    Event::Line(json!({ "type": "control_request", "request_id": id,
        "request": { "subtype": "can_use_tool", "tool_name": call.tool, "input": call.input } }))
}

impl<K> Asks<K> {
    /// Asks the user about the calls of a request; all of them have to be allowed. Before a change to the game its
    /// state is kept (the hook Claude Code runs), then it asks.
    pub fn ask(&mut self, rpc: Value, kind: K, calls: Vec<Call>) -> Vec<Event> {
        let mut events = Vec::new();
        let mut left = Vec::new();
        for call in calls {
            self.count += 1;
            let id = format!("ask-{}", self.count);
            events.push(if super::edits::writes_game(&call.tool) {
                Event::Line(json!({ "type": "control_request", "request_id": id, "request": {
                    "subtype": "hook_callback", "callback_id": super::edits::SNAPSHOT_HOOK,
                    "input": { "tool_name": call.tool, "tool_input": call.input, "tool_use_id": call.id } } }))
            } else {
                can_use_tool(&id, &call)
            });
            left.push((id, call));
        }
        self.waiting.push(Waiting { rpc, kind, left });
        events
    }

    /// The chat's answer. Once a request has all of its own: its id, its kind, and the answer (None: declined).
    pub fn answered(&mut self, id: &str, response: &Value) -> (Vec<Event>, Option<Answered<K>>) {
        let Some(at) = self
            .waiting
            .iter()
            .position(|w| w.left.iter().any(|(i, _)| i == id))
        else {
            return (Vec::new(), None);
        };
        let waiting = &mut self.waiting[at];
        match response["behavior"].as_str() {
            // The hook's answer: the state is kept, now the user is asked.
            None => {
                let call = waiting.left.iter().find(|(i, _)| i == id);
                (
                    call.map(|(i, c)| can_use_tool(i, c)).into_iter().collect(),
                    None,
                )
            }
            Some("allow") => {
                waiting.left.retain(|(i, _)| i != id);
                if !waiting.left.is_empty() {
                    return (Vec::new(), None);
                }
                let w = self.waiting.remove(at);
                (
                    Vec::new(),
                    Some((w.rpc, w.kind, Some(response["updatedInput"].clone()))),
                )
            }
            Some(_) => {
                let mut w = self.waiting.remove(at);
                w.left.retain(|(i, _)| i != id);
                (withdraw(&w.left), Some((w.rpc, w.kind, None)))
            }
        }
    }

    /// The program no longer waits for this one.
    pub fn resolved(&mut self, rpc: &Value) -> Vec<Event> {
        match self.waiting.iter().position(|w| w.rpc == *rpc) {
            Some(at) => withdraw(&self.waiting.remove(at).left),
            None => Vec::new(),
        }
    }

    /// The turn ended: nothing waits any more. What is to be told of each request, too.
    pub fn end(&mut self) -> (Vec<Event>, Vec<(Value, K)>) {
        let all = std::mem::take(&mut self.waiting);
        let events = all.iter().flat_map(|w| withdraw(&w.left)).collect();
        (events, all.into_iter().map(|w| (w.rpc, w.kind)).collect())
    }
}

fn withdraw(left: &[(String, Call)]) -> Vec<Event> {
    left.iter()
        .map(|(id, _)| Event::Line(json!({ "type": "control_cancel_request", "request_id": id })))
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::contrib::chat::transcript::{ChatItem, Transcript};

    /// The transcript the chat makes of an adapter's events.
    pub fn shown(events: &[Event]) -> Transcript {
        let mut t = Transcript::new(Vec::new());
        for e in events {
            if let Event::Line(line) = e {
                t.ingest(line);
            }
        }
        t
    }

    pub fn to_program(events: &[Event]) -> Vec<Value> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::ToProgram(v) => Some(v.clone()),
                _ => None,
            })
            .collect()
    }

    /// The approvals asked for: their ids, tools and input.
    pub fn asked(events: &[Event]) -> Vec<(String, String, Value)> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Line(l) if l["request"]["subtype"] == "can_use_tool" => Some((
                    text(l, "request_id"),
                    text(&l["request"], "tool_name"),
                    l["request"]["input"].clone(),
                )),
                _ => None,
            })
            .collect()
    }

    /// The chat's answer to an approval.
    pub fn answer(id: &str, allow: bool) -> Value {
        let behavior = if allow { "allow" } else { "deny" };
        json!({ "type": "control_response", "response": { "request_id": id,
            "response": { "behavior": behavior, "updatedInput": {} } } })
    }

    pub fn user(words: &str) -> Value {
        json!({ "type": "user", "message": { "role": "user", "content": words } })
    }

    #[test]
    fn a_turns_end_reads_as_claude_codes() {
        let used = Used {
            input: 1000,
            cached: 600,
            output: 50,
            window: Some(272_000),
        };
        let t = shown(&[line_context(1050), line_result(None, used, Some(12))]);
        let Some(ChatItem::Result {
            is_error: false,
            input_tokens,
            output_tokens,
            tokens,
            ..
        }) = t.items.last()
        else {
            panic!("{:?}", t.items.len());
        };
        assert_eq!((*input_tokens, *output_tokens), (Some(1000), Some(50)));
        assert_eq!((tokens.uncached, tokens.cache_read), (Some(400), Some(600)));
        assert_eq!(
            (tokens.context, tokens.context_window),
            (Some(1050), Some(272_000))
        );
    }

    #[test]
    fn a_request_is_allowed_only_when_all_of_it_is() {
        let call = |n: &str| Call {
            tool: "Edit".into(),
            input: json!({ "file_path": n }),
            id: None,
        };
        let mut asks = Asks::<()>::default();
        let ids = |e: &[Event]| -> Vec<String> { asked(e).into_iter().map(|a| a.0).collect() };
        let yes = json!({ "behavior": "allow" });
        let shown = ids(&asks.ask(json!(7), (), vec![call("a"), call("b")]));
        assert!(asks.answered(&shown[0], &yes).1.is_none());
        let (_, done) = asks.answered(&shown[1], &yes);
        assert!(matches!(done, Some((rpc, (), Some(_))) if rpc == 7));
        // One declined: all of it is, and the others are not asked about any more.
        let shown = ids(&asks.ask(json!(8), (), vec![call("a"), call("b")]));
        let (events, done) = asks.answered(&shown[0], &json!({ "behavior": "deny" }));
        assert!(matches!(done, Some((rpc, (), None)) if rpc == 8));
        assert_eq!(events.len(), 1);
        assert!(asks.answered(&shown[1], &yes).1.is_none(), "too late");
    }

    #[test]
    fn a_change_to_the_game_keeps_its_state_before_it_asks() {
        let mut asks = Asks::<()>::default();
        let events = asks.ask(
            json!(1),
            (),
            vec![Call {
                tool: "mcp__studio__memory_patch".into(),
                input: json!({ "address": "0x10" }),
                id: Some("c1".into()),
            }],
        );
        assert!(asked(&events).is_empty());
        let Event::Line(hook) = &events[0] else {
            panic!()
        };
        assert_eq!(hook["request"]["input"]["tool_use_id"], "c1");
        let (events, done) = asks.answered("ask-1", &json!({}));
        assert!(done.is_none());
        assert_eq!(asked(&events)[0].1, "mcp__studio__memory_patch");
    }

    #[test]
    fn finds_what_npm_installed() {
        let root = std::env::temp_dir().join(format!("cds-engine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let put = |path: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "").unwrap();
            path
        };
        let folders = [root.join("npm"), root.join("node")];
        assert_eq!(find_in(Engine::ChatGpt, None, &folders), None);
        let shim = put("npm/codex.cmd");
        let codex = put(&format!(
            "npm/node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/bin/{}",
            exe("codex")
        ));
        let script = put("npm/node_modules/@google/gemini-cli/bundle/gemini.js");
        let same = |found: Option<Launch>, path: &Path| {
            found.is_some_and(|l| l.program.canonicalize().unwrap() == path.canonicalize().unwrap())
        };
        assert!(same(find_in(Engine::ChatGpt, None, &folders), &codex));
        assert!(same(
            find_in(Engine::ChatGpt, Some(&shim), &folders),
            &codex
        ));
        assert_eq!(find_in(Engine::Gemini, None, &folders), None, "no Node.js");
        let node = put(&format!("node/{}", exe("node")));
        let gemini = find_in(Engine::Gemini, None, &folders).unwrap();
        assert_eq!(gemini.program, node);
        assert_eq!(gemini.args, [native(&script).display().to_string()]);
        // A path that is set and not there is not looked for elsewhere.
        let gone = root.join("gone.exe");
        assert_eq!(find_in(Engine::ChatGpt, Some(&gone), &folders), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_the_version_each_says() {
        let version = |said| version_in(said);
        assert_eq!(version("2.1.289 (Claude Code)\n").unwrap(), "2.1.289");
        assert_eq!(version("codex-cli 0.180.0\r\n").unwrap(), "0.180.0");
        assert_eq!(version("0.74.1\n").unwrap(), "0.74.1");
        assert_eq!(version("not found"), None);
    }
}
