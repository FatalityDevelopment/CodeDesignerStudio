//! ChatGPT in the chat: OpenAI's Codex CLI as its app server (`codex app-server`, JSON-RPC a line at a time), with the
//! user's own ChatGPT sign-in or OpenAI key, which Codex keeps. This translates between it and the chat (`engine.rs`).
//!
//! What it may do without asking (the chat's mode):
//! - ask: Codex asks about every edit and every command it does not know to only read (`untrusted`).
//! - acceptEdits: the same, and edits of files in the project are allowed for the user here.
//! - auto: it works in its sandbox (the open folder, no network) and asks to go beyond it (`on-request`).
//! - plan: the sandbox lets it only read, and whatever would change something is declined.
//!
//! A thread is always started read-only and each turn gets its own sandbox: a thread started with a writable one makes
//! Codex add the folder to the trusted projects of the user's config.toml.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use super::{
    allowed,
    engine::{
        Asks, Before, Call, Engine, Event, Sent, Start, Used, line_capabilities, line_context,
        line_init, line_lost, line_more, line_refused, line_result, line_text, line_tool,
        line_tool_result, read_sent, text,
    },
};

const PLAN: &str = "Plan only: read what you need and answer with a plan. Do not edit files, run commands that change \
    anything, or write to the game's memory.";

/// Our requests, by id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Request {
    Initialize = 1,
    Account,
    Models,
    Config,
    Thread,
    Turn,
    Interrupt,
    Compact,
}

impl Request {
    const ALL: [Request; 8] = [
        Request::Initialize,
        Request::Account,
        Request::Models,
        Request::Config,
        Request::Thread,
        Request::Turn,
        Request::Interrupt,
        Request::Compact,
    ];
}

/// What a request of Codex's asks, for the answer it takes.
enum Kind {
    /// A command or a file change.
    Decision,
    /// A call of an MCP server's tool.
    Tool,
    /// Questions: each one's text and the id its answer goes under.
    Questions(Vec<(String, String)>),
}

pub struct Codex {
    start: Start,
    /// Signed in (or it needs no sign-in).
    ready: bool,
    /// Its configuration is read, and the thread asked for.
    configured: bool,
    opened: bool,
    thread: Option<String>,
    turn: Option<String>,
    /// A message is on its way or being answered.
    busy: bool,
    interrupted: bool,
    /// The message to send once there is a thread.
    pending: Option<(String, Vec<(String, String)>)>,
    /// The chat's `initialize`, answered with the models once they are known.
    asked_models: Option<String>,
    models: Option<Value>,
    /// The model Codex takes when none is chosen.
    own_model: String,
    model: String,
    servers: Vec<(String, String)>,
    asks: Asks<Kind>,
    /// Files being changed, by the item's id, and MCP calls that run.
    changes: HashMap<String, Vec<Value>>,
    calls: Vec<(String, String, Value)>,
    /// Texts that came in pieces.
    streamed: HashSet<String>,
    /// The call that started each agent, by the agent's thread.
    agents: HashMap<String, String>,
    used: Used,
    plans: u64,
    /// Said once in a turn: that it tries again.
    retrying: bool,
}

impl Codex {
    pub fn new(start: Start) -> Self {
        Self {
            start,
            ready: false,
            configured: false,
            opened: false,
            thread: None,
            turn: None,
            busy: false,
            interrupted: false,
            pending: None,
            asked_models: None,
            models: None,
            own_model: String::new(),
            model: String::new(),
            servers: Vec::new(),
            asks: Asks::default(),
            changes: HashMap::new(),
            calls: Vec::new(),
            streamed: HashSet::new(),
            agents: HashMap::new(),
            used: Used::default(),
            plans: 0,
            retrying: false,
        }
    }

    pub fn begin(&mut self) -> Vec<Event> {
        vec![request(
            Request::Initialize,
            "initialize",
            json!({
                "clientInfo": { "name": "code-designer-studio", "title": "Code Designer Studio", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": true, "requestAttestation": false },
            }),
        )]
    }

    // ── From the chat ───────────────────────────────────────────────────────

    pub fn sent(&mut self, message: &Value) -> Vec<Event> {
        match read_sent(message) {
            Sent::Initialize(id) => {
                self.asked_models = Some(id);
                self.tell_models()
            }
            Sent::User(words, pictures) => {
                self.busy = true;
                self.interrupted = false;
                self.retrying = false;
                self.used = Used::default();
                self.pending = Some((words, pictures));
                self.go_on()
            }
            Sent::Interrupt => {
                self.interrupted = true;
                self.interrupt()
            }
            Sent::Question(id) => vec![line_refused(
                &id,
                "Only Claude Code reports this.".to_owned(),
            )],
            Sent::Answer(id, response) => {
                let (mut events, done) = self.asks.answered(&id, &response);
                if let Some((rpc, kind, answer)) = done {
                    events.push(reply(&rpc, answer_of(&kind, answer.as_ref())));
                }
                events
            }
            Sent::Other => Vec::new(),
        }
    }

    fn interrupt(&mut self) -> Vec<Event> {
        if self.pending.take().is_some() {
            return self.end(Some("Stopped before it began."), None);
        }
        match (&self.thread, &self.turn) {
            (Some(thread), Some(turn)) => vec![request(
                Request::Interrupt,
                "turn/interrupt",
                json!({ "threadId": thread, "turnId": turn }),
            )],
            // Its id is on its way: stopped as soon as it is here.
            _ => Vec::new(),
        }
    }

    /// Sends the message that waits, once there is a thread for it.
    fn go_on(&mut self) -> Vec<Event> {
        let Some(thread) = self.thread.clone().filter(|_| self.ready) else {
            return Vec::new();
        };
        let Some((words, pictures)) = self.pending.take() else {
            return Vec::new();
        };
        if words.split_whitespace().next() == Some("/compact") {
            return vec![request(
                Request::Compact,
                "thread/compact/start",
                json!({ "threadId": thread }),
            )];
        }
        let mut input: Vec<Value> = pictures
            .iter()
            .map(|(media, data)| json!({ "type": "image", "url": format!("data:{media};base64,{data}") }))
            .collect();
        if !words.is_empty() {
            input.push(json!({ "type": "text", "text": words, "text_elements": [] }));
        }
        let mut params = json!({
            "threadId": thread, "input": input,
            "approvalPolicy": self.approval(), "sandboxPolicy": self.sandbox(),
        });
        if !self.start.effort.is_empty() {
            params["effort"] = self.start.effort.clone().into();
        }
        vec![request(Request::Turn, "turn/start", params)]
    }

    fn approval(&self) -> &'static str {
        match self.start.mode.as_str() {
            "auto" | "plan" => "on-request",
            _ => "untrusted",
        }
    }

    fn sandbox(&self) -> Value {
        if self.start.mode == "plan" {
            return json!({ "type": "readOnly", "networkAccess": false });
        }
        let roots: Vec<&PathBuf> = std::iter::once(&self.start.cwd)
            .chain(&self.start.add_dir)
            .collect();
        json!({ "type": "workspaceWrite", "writableRoots": roots, "networkAccess": false,
            "excludeTmpdirEnvVar": false, "excludeSlashTmp": false })
    }

    /// Opens the thread, once. Going on with Codex's own model needs that model's name first.
    fn open_when_known(&mut self) -> Vec<Event> {
        let named = self.start.resume.is_none()
            || !self.start.model.is_empty()
            || (self.configured && self.models.is_some());
        if self.opened || !self.ready || !named {
            return Vec::new();
        }
        self.opened = true;
        vec![self.open()]
    }

    /// Begins the thread, or goes on with the one the chat has.
    fn open(&self) -> Event {
        let mut config = serde_json::Map::new();
        for s in &self.start.servers {
            let start = format!("mcp__{}__", s.name);
            let looking: serde_json::Map<String, Value> = self
                .start
                .allowed
                .iter()
                .filter_map(|t| t.strip_prefix(&start))
                .map(|t| (t.to_owned(), json!({ "approval_mode": "approve" })))
                .collect();
            config.insert(
                format!("mcp_servers.{}", s.name),
                // The token is named, not written: Codex passes it on from its own environment.
                json!({ "command": s.command, "args": s.args, "env_vars": s.env, "tools": looking }),
            );
        }
        let mut instructions = self.start.instructions.clone();
        if self.start.mode == "plan" {
            instructions.push_str("\n\n");
            instructions.push_str(PLAN);
        }
        let mut params = json!({
            "cwd": self.start.cwd, "approvalPolicy": self.approval(), "sandbox": "read-only",
            "config": config, "developerInstructions": instructions,
        });
        // A thread keeps its last model: gone on with, it is told Codex's own when none is chosen now.
        let model = match (&self.start.resume, self.start.model.is_empty()) {
            (_, false) => &self.start.model,
            (Some(_), true) => &self.own_model,
            (None, true) => "",
        };
        if !model.is_empty() {
            params["model"] = model.into();
        }
        match &self.start.resume {
            Some(id) => {
                params["threadId"] = id.clone().into();
                params["excludeTurns"] = true.into();
                request(Request::Thread, "thread/resume", params)
            }
            None => request(Request::Thread, "thread/start", params),
        }
    }

    fn tell_models(&mut self) -> Vec<Event> {
        match (&self.models, self.asked_models.take()) {
            (Some(models), Some(id)) => vec![line_capabilities(&id, models.clone())],
            (_, id) => {
                self.asked_models = id;
                Vec::new()
            }
        }
    }

    /// Ends the turn in the chat.
    fn end(&mut self, error: Option<&str>, took: Option<u64>) -> Vec<Event> {
        let (mut events, left) = self.asks.end();
        events.extend(
            left.iter()
                .map(|(rpc, kind)| reply(rpc, answer_of(kind, None))),
        );
        self.turn = None;
        self.calls.clear();
        self.changes.clear();
        self.pending = None;
        if std::mem::take(&mut self.busy) {
            events.push(line_result(error, self.used, took));
        }
        events
    }

    /// Ends the turn with a problem that a new start may solve.
    fn give_up(&mut self, error: &str) -> Vec<Event> {
        // First, so that a message still in the queue starts it again.
        let mut events = vec![Event::Stop];
        events.extend(self.end(Some(error), None));
        events
    }

    // ── From Codex ──────────────────────────────────────────────────────────

    pub fn received(&mut self, message: &Value) -> Vec<Event> {
        let method = message["method"].as_str();
        match (method, message.get("id")) {
            (Some(method), Some(id)) => self.asked(method, id, &message["params"]),
            (Some(method), None) => self.told(method, &message["params"]),
            (None, Some(id)) => {
                let Some(request) = Request::ALL
                    .into_iter()
                    .find(|r| Some(*r as u64) == id.as_u64())
                else {
                    return Vec::new();
                };
                let result = match message.get("error") {
                    Some(e) => Err(text(e, "message")),
                    None => Ok(&message["result"]),
                };
                self.answered(request, result)
            }
            (None, None) => Vec::new(),
        }
    }

    fn answered(&mut self, to: Request, result: Result<&Value, String>) -> Vec<Event> {
        match (to, result) {
            (Request::Initialize, Ok(_)) => vec![
                Event::ToProgram(json!({ "method": "initialized" })),
                request(Request::Account, "account/read", json!({})),
                request(Request::Models, "model/list", json!({})),
                request(
                    Request::Config,
                    "config/read",
                    json!({ "cwd": self.start.cwd, "excludeOrigins": true }),
                ),
            ],
            (Request::Initialize, Err(e)) => self.give_up(&format!(
                "Codex could not start: {e} (it may be too old: npm install -g @openai/codex)"
            )),
            (Request::Account, account) => {
                if signed_out(account.unwrap_or(&Value::Null)) {
                    return self.give_up(SIGNED_OUT);
                }
                self.ready = true;
                self.open_when_known()
            }
            (Request::Models, models) => {
                let models = models.unwrap_or(&Value::Null);
                if self.own_model.is_empty() {
                    self.own_model = models["data"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|m| m["isDefault"] == true)
                        .map(|m| text(m, "model"))
                        .unwrap_or_default();
                }
                self.models = Some(capabilities(models));
                let mut events = self.tell_models();
                events.extend(self.open_when_known());
                events
            }
            (Request::Config, config) => {
                let config = config.unwrap_or(&Value::Null);
                let own = text(&config["config"], "model");
                if !own.is_empty() {
                    self.own_model = own;
                }
                self.configured = true;
                self.open_when_known()
            }
            (Request::Thread, Ok(result)) => {
                let id = text(&result["thread"], "id");
                self.model = text(result, "model");
                self.thread = Some(id.clone());
                let mut events = vec![line_init(&id, &self.model, &self.servers)];
                events.extend(self.go_on());
                events
            }
            (Request::Thread, Err(e)) => match self.start.resume.take() {
                Some(id) => vec![Event::Log(format!("Codex: {e}")), line_lost(&id)],
                None => self.give_up(&format!("Codex could not begin: {e}")),
            },
            (Request::Turn, Ok(result)) => {
                self.turn = Some(text(&result["turn"], "id")).filter(|t| !t.is_empty());
                if self.interrupted {
                    return self.interrupt();
                }
                Vec::new()
            }
            (Request::Turn | Request::Compact, Err(e)) => self.end(Some(&e), None),
            // The turn ended by itself just before.
            (Request::Interrupt | Request::Compact, _) => Vec::new(),
        }
    }

    fn told(&mut self, method: &str, p: &Value) -> Vec<Event> {
        // Agents it started have threads of their own, which say the same things.
        let thread = p["threadId"].as_str();
        let ours = thread.is_none() || thread == self.thread.as_deref();
        let parent = thread
            .filter(|_| !ours)
            .and_then(|t| self.agents.get(t))
            .cloned();
        let parent = parent.as_deref();
        let item = || text(p, "itemId");
        match method {
            "item/agentMessage/delta" => {
                self.streamed.insert(item());
                line_more(&item(), 0, false, &text(p, "delta"), parent).into()
            }
            "item/reasoning/summaryTextDelta" => {
                self.streamed.insert(item());
                let part = p["summaryIndex"].as_u64().unwrap_or(0);
                line_more(&item(), part, true, &text(p, "delta"), parent).into()
            }
            "item/started" => self.item(&p["item"], false, parent),
            "item/completed" => self.item(&p["item"], true, parent),
            "serverRequest/resolved" => self.asks.resolved(&p["requestId"]),
            "mcpServer/startupStatus/updated" if ours => {
                let name = text(p, "name");
                let status = match p["status"].as_str() {
                    Some("ready") => "connected",
                    Some("starting") => "pending",
                    _ => "failed",
                };
                match self.servers.iter_mut().find(|s| s.0 == name) {
                    Some(s) => s.1 = status.into(),
                    None => self.servers.push((name.clone(), status.into())),
                }
                let mut events = Vec::new();
                if status == "failed" {
                    let why = text(p, "error");
                    events.push(Event::Log(format!(
                        "Codex: MCP server {name} did not start. {why}"
                    )));
                }
                // The thread's own id comes with the answer to it: the servers may be quicker.
                if let Some(id) = &self.thread {
                    events.push(line_init(id, &self.model, &self.servers));
                }
                events
            }
            "warning" | "configWarning" => {
                let words = [text(p, "summary"), text(p, "message"), text(p, "details")];
                let words: Vec<&str> = words
                    .iter()
                    .map(String::as_str)
                    .filter(|w| !w.is_empty())
                    .collect();
                vec![Event::Log(format!("Codex: {}", words.join(" ")))]
            }
            _ if !ours => Vec::new(),
            "turn/started" => {
                self.turn = Some(text(&p["turn"], "id"));
                if self.interrupted {
                    return self.interrupt();
                }
                Vec::new()
            }
            "turn/plan/updated" => {
                self.plans += 1;
                let steps: Vec<Value> = p["plan"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| {
                        let status = match s["status"].as_str() {
                            Some("completed") => "completed",
                            Some("inProgress") => "in_progress",
                            _ => "pending",
                        };
                        json!({ "content": s["step"], "status": status })
                    })
                    .collect();
                let id = format!("plan-{}-{}", text(p, "turnId"), self.plans);
                vec![
                    line_tool(&id, "TodoWrite", json!({ "todos": steps }), None),
                    line_tool_result(&id, json!(""), false, None),
                ]
            }
            "thread/tokenUsage/updated" => {
                let last = &p["tokenUsage"]["last"];
                let n = |k: &str| last[k].as_u64().unwrap_or(0);
                // A thread gone on with tells its last turn's again.
                if self.turn.as_deref() == p["turnId"].as_str() {
                    self.used.input += n("inputTokens");
                    self.used.cached += n("cachedInputTokens");
                    self.used.output += n("outputTokens");
                }
                self.used.window = p["tokenUsage"]["modelContextWindow"].as_u64();
                vec![line_context(n("inputTokens") + n("outputTokens"))]
            }
            "error" if p["willRetry"] == true => {
                if std::mem::replace(&mut self.retrying, true) {
                    return Vec::new();
                }
                let why = text(&p["error"], "message");
                vec![Event::Notice(
                    false,
                    format!("Codex is trying again: {why}"),
                )]
            }
            "turn/completed" => {
                let turn = &p["turn"];
                let took = turn["durationMs"].as_u64();
                match turn["status"].as_str() {
                    Some("failed") => {
                        let error = &turn["error"];
                        let mut why = text(error, "message");
                        let more = text(error, "additionalDetails");
                        if !more.is_empty() {
                            why = format!("{why}\n{more}");
                        }
                        if error["codexErrorInfo"] == "unauthorized" {
                            return self.give_up(&format!("{why}\n{SIGNED_OUT}"));
                        }
                        self.end(Some(&why), took)
                    }
                    Some("interrupted") => self.end(Some("The turn was stopped."), took),
                    _ => self.end(None, took),
                }
            }
            _ => Vec::new(),
        }
    }

    /// An item of a turn, as it starts and once it is done.
    fn item(&mut self, item: &Value, done: bool, parent: Option<&str>) -> Vec<Event> {
        let id = text(item, "id");
        let failed = !matches!(
            item["status"].as_str(),
            None | Some("completed" | "inProgress")
        );
        // A call shown as it starts, with its result once it is done.
        let call = |name: &str, input: Value, result: Value, failed: bool| {
            let mut events = vec![line_tool(&id, name, input, parent)];
            if done {
                events.push(line_tool_result(&id, result, failed, parent));
            }
            events
        };
        match item["type"].as_str() {
            Some("agentMessage" | "plan") if done => {
                let words = text(item, "text");
                if words.trim().is_empty() {
                    return Vec::new();
                }
                line_text(&id, 0, false, &words, parent).into()
            }
            Some("reasoning") if done => {
                if self.streamed.contains(&id) {
                    return Vec::new();
                }
                let parts = super::engine::strings(&item["summary"]);
                parts
                    .iter()
                    .enumerate()
                    .flat_map(|(i, part)| line_text(&id, i as u64, true, part, parent))
                    .collect()
            }
            Some("commandExecution") => {
                let (tool, input) = self.command(&text(item, "command"), item["cwd"].as_str());
                let failed = failed || item["exitCode"].as_i64().is_some_and(|c| c != 0);
                let mut output = text(item, "aggregatedOutput");
                if let Some(code) = item["exitCode"].as_i64().filter(|c| *c != 0) {
                    output = format!("{}\n(exit code {code})", output.trim_end());
                }
                if item["status"] == "declined" {
                    output = "Not run: it was declined.".into();
                }
                call(tool, input, json!(output), failed)
            }
            Some("fileChange") => self.file_change(item, &id, done, failed, parent),
            Some("mcpToolCall") => {
                let name = format!("mcp__{}__{}", text(item, "server"), text(item, "tool"));
                let input = item["arguments"].clone();
                self.calls.retain(|c| c.0 != id);
                if !done {
                    self.calls.push((id.clone(), name.clone(), input.clone()));
                }
                let error = text(&item["error"], "message");
                let content = if error.is_empty() {
                    Value::Array(
                        item["result"]["content"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(content_block)
                            .collect(),
                    )
                } else {
                    json!(error)
                };
                call(&name, input, content, failed || !error.is_empty())
            }
            Some("webSearch") => {
                let action = &item["action"];
                match action["url"].as_str() {
                    Some(url) => call("WebFetch", json!({ "url": url }), json!(""), false),
                    None => call(
                        "WebSearch",
                        json!({ "query": item["query"] }),
                        json!(""),
                        false,
                    ),
                }
            }
            Some("imageView") => call(
                "Read",
                json!({ "file_path": item["path"] }),
                json!(""),
                false,
            ),
            Some("collabAgentToolCall") if item["tool"] == "spawnAgent" => {
                let prompt = text(item, "prompt");
                for thread in super::engine::strings(&item["receiverThreadIds"]) {
                    self.agents.insert(thread, id.clone());
                }
                let first: String = prompt
                    .lines()
                    .next()
                    .unwrap_or("Agent")
                    .chars()
                    .take(80)
                    .collect();
                call(
                    "Agent",
                    json!({ "description": first, "prompt": prompt }),
                    json!("It works on its own now."),
                    failed,
                )
            }
            Some("contextCompaction") if done => vec![Event::Notice(
                false,
                "The conversation so far was summarised, to free the context.".into(),
            )],
            _ => Vec::new(),
        }
    }

    /// A command as the chat shows it: the tool, and what it runs.
    fn command(&self, line: &str, cwd: Option<&str>) -> (&'static str, Value) {
        let (tool, mut command) = unwrapped(line);
        // Where it runs is part of what it does.
        if let Some(cwd) = cwd.filter(|c| !super::edits::same(Path::new(c), &self.start.cwd)) {
            command = format!("cd \"{cwd}\" && {command}");
        }
        (tool, json!({ "command": command }))
    }

    fn file_change(
        &mut self,
        item: &Value,
        id: &str,
        done: bool,
        failed: bool,
        parent: Option<&str>,
    ) -> Vec<Event> {
        let changes = item["changes"].as_array().cloned().unwrap_or_default();
        let mut events = Vec::new();
        for (i, call) in self.edits(id, &changes).into_iter().enumerate() {
            if !done && let Some(path) = call.input["file_path"].as_str() {
                let path = PathBuf::from(path);
                // Codex may have written it by now (it asks only in some modes), so its content before is worked
                // out from the change.
                let now = std::fs::read(&path);
                let before = match (changes.get(i), now) {
                    (_, Err(e)) if e.kind() != std::io::ErrorKind::NotFound => Before::Unknown,
                    // It asks first: nothing is written yet.
                    (_, Ok(now)) if self.approval() == "untrusted" => Before::Was(now),
                    (Some(change), now) => before(change, now.ok()),
                    // Where a file moved to.
                    (None, Ok(now)) => Before::Was(now),
                    (None, Err(_)) => Before::Missing,
                };
                events.push(Event::Snapshot(path, before));
            }
            let call_id = call.id.clone().unwrap_or_default();
            events.push(line_tool(&call_id, &call.tool, call.input, parent));
            if done {
                let words = match item["status"].as_str() {
                    Some("declined") => "Not changed: it was declined.",
                    _ if failed => "The change could not be made.",
                    _ => "",
                };
                events.push(line_tool_result(&call_id, json!(words), failed, parent));
            }
        }
        if done {
            self.changes.remove(id);
        } else {
            self.changes.insert(id.to_owned(), changes);
        }
        events
    }

    /// The edits of a change, one for each file; then one for each place a file moves to.
    fn edits(&self, id: &str, changes: &[Value]) -> Vec<Call> {
        let path = |p: &str| self.start.cwd.join(p).display().to_string();
        let mut calls: Vec<(&str, Value)> = changes
            .iter()
            .map(|c| {
                let (file, diff) = (path(&text(c, "path")), text(c, "diff"));
                match c["kind"]["type"].as_str() {
                    Some("add") => ("Write", json!({ "file_path": file, "content": diff })),
                    Some("delete") => (
                        "Edit",
                        json!({ "file_path": file, "old_string": diff, "new_string": "" }),
                    ),
                    _ => {
                        let edits: Vec<Value> = hunks(&diff)
                            .iter()
                            .map(|h| json!({ "old_string": h.side('-').join("\n"), "new_string": h.side('+').join("\n") }))
                            .collect();
                        ("MultiEdit", json!({ "file_path": file, "edits": edits }))
                    }
                }
            })
            .collect();
        for to in changes
            .iter()
            .filter_map(|c| c["kind"]["move_path"].as_str())
        {
            calls.push(("MultiEdit", json!({ "file_path": path(to), "edits": [] })));
        }
        calls
            .into_iter()
            .enumerate()
            .map(|(i, (tool, input))| Call {
                tool: tool.into(),
                input,
                id: Some(format!("{id}#{i}")),
            })
            .collect()
    }

    /// Codex asks for something.
    fn asked(&mut self, method: &str, rpc: &Value, p: &Value) -> Vec<Event> {
        let planning = self.start.mode == "plan";
        let decline = |kind: Kind| vec![reply(rpc, answer_of(&kind, None))];
        match method {
            "item/commandExecution/requestApproval" => {
                if planning {
                    return decline(Kind::Decision);
                }
                let (tool, mut input) = self.command(&text(p, "command"), p["cwd"].as_str());
                let mut why = text(p, "reason");
                // More than the sandbox lets it: never taken as allowed by an earlier answer.
                if let Some(host) = p["networkApprovalContext"]["host"].as_str() {
                    why = format!("It wants to reach {host}. {why}");
                    input["dangerouslyDisableSandbox"] = true.into();
                }
                if !p["additionalPermissions"].is_null() {
                    why = format!(
                        "{why} It asks for more access: {}",
                        p["additionalPermissions"]
                    );
                    input["dangerouslyDisableSandbox"] = true.into();
                }
                // Outside `untrusted` it only asks to leave the sandbox.
                if self.approval() == "on-request" {
                    input["dangerouslyDisableSandbox"] = true.into();
                }
                if !why.trim().is_empty() {
                    input["description"] = why.trim().into();
                }
                let call = Call {
                    tool: tool.into(),
                    input,
                    id: p["itemId"].as_str().map(str::to_owned),
                };
                self.asks.ask(rpc.clone(), Kind::Decision, vec![call])
            }
            "item/fileChange/requestApproval" => {
                let id = text(p, "itemId");
                let calls = match self.changes.get(&id) {
                    Some(changes) if !planning => self.edits(&id, changes),
                    // What it would change is not known: not allowed unseen.
                    _ => return decline(Kind::Decision),
                };
                let inside = |c: &Call| allowed::key(&c.tool, &c.input, &self.start.cwd).is_some();
                if self.start.mode == "acceptEdits"
                    && p["grantRoot"].is_null()
                    && calls.iter().all(inside)
                {
                    return vec![reply(rpc, answer_of(&Kind::Decision, Some(&Value::Null)))];
                }
                self.asks.ask(rpc.clone(), Kind::Decision, calls)
            }
            "mcpServer/elicitation/request" => {
                let meta = &p["_meta"];
                // A server's own form: the chat has none to show for it.
                if meta["codex_approval_kind"] != "mcp_tool_call" {
                    let mut events = decline(Kind::Tool);
                    events.push(Event::Notice(
                        false,
                        format!(
                            "The MCP server {} asked something the chat cannot show, so it was declined: {}",
                            text(p, "serverName"),
                            text(p, "message")
                        ),
                    ));
                    return events;
                }
                let tool = format!(
                    "mcp__{}__{}",
                    text(p, "serverName"),
                    text(meta, "tool_name")
                );
                if planning && super::edits::writes_game(&tool) {
                    return decline(Kind::Tool);
                }
                let input = match &meta["tool_params"] {
                    Value::Null => json!({}),
                    params => params.clone(),
                };
                let id = self
                    .calls
                    .iter()
                    .rev()
                    .find(|c| c.1 == tool && (c.2 == input || meta["tool_params"].is_null()))
                    .map(|c| c.0.clone());
                self.asks
                    .ask(rpc.clone(), Kind::Tool, vec![Call { tool, input, id }])
            }
            "item/tool/requestUserInput" => {
                let list = p["questions"].as_array().cloned().unwrap_or_default();
                // The chat's card has options to pick, not a field to type in.
                let pickable = |q: &Value| {
                    q["options"].as_array().is_some_and(|o| !o.is_empty()) && q["isSecret"] != true
                };
                if list.is_empty() || !list.iter().all(pickable) {
                    let mut events = decline(Kind::Questions(Vec::new()));
                    let words: Vec<String> = list.iter().map(|q| text(q, "question")).collect();
                    events.push(Event::Notice(
                        false,
                        format!(
                            "It asked, and can be answered with a message: {}",
                            words.join(" ")
                        ),
                    ));
                    return events;
                }
                let kind = Kind::Questions(
                    list.iter()
                        .map(|q| (text(q, "question"), text(q, "id")))
                        .collect(),
                );
                let questions: Vec<Value> = list
                    .iter()
                    .map(|q| json!({ "question": q["question"], "header": q["header"], "options": q["options"], "multiSelect": false }))
                    .collect();
                let call = Call {
                    tool: "AskUserQuestion".into(),
                    input: json!({ "questions": questions }),
                    id: None,
                };
                self.asks.ask(rpc.clone(), kind, vec![call])
            }
            // More access for the rest of the turn: it asks for each command instead.
            "item/permissions/requestApproval" => vec![Event::ToProgram(
                json!({ "id": rpc, "result": { "permissions": {}, "scope": "turn" } }),
            )],
            _ => vec![Event::ToProgram(
                json!({ "id": rpc, "error": { "code": -32601, "message": format!("{method} is not supported") } }),
            )],
        }
    }
}

const SIGNED_OUT: &str = "Codex is not signed in: sign in with ChatGPT in Accounts (or run `codex login`), then send again.";

/// Whether `account/read` says there is no sign-in, and one is needed.
pub fn signed_out(answer: &Value) -> bool {
    answer["account"].is_null() && answer["requiresOpenaiAuth"] == true
}

fn request(id: Request, method: &str, params: Value) -> Event {
    Event::ToProgram(json!({ "id": id as u64, "method": method, "params": params }))
}

fn reply(rpc: &Value, result: Value) -> Event {
    Event::ToProgram(json!({ "id": rpc, "result": result }))
}

/// The answer to a request; None: declined.
fn answer_of(kind: &Kind, answer: Option<&Value>) -> Value {
    match kind {
        Kind::Decision => {
            json!({ "decision": if answer.is_some() { "accept" } else { "decline" } })
        }
        Kind::Tool => match answer {
            Some(_) => json!({ "action": "accept", "content": {}, "_meta": null }),
            None => json!({ "action": "decline", "content": null, "_meta": null }),
        },
        Kind::Questions(questions) => {
            let answers: serde_json::Map<String, Value> = answer
                .map(|a| {
                    questions
                        .iter()
                        .filter_map(|(question, id)| {
                            let chosen = a["answers"][question].as_str()?;
                            Some((id.clone(), json!({ "answers": [chosen] })))
                        })
                        .collect()
                })
                .unwrap_or_default();
            json!({ "answers": answers })
        }
    }
}

/// Codex's models as Claude Code lists its own, for the chat's pickers.
pub fn capabilities(list: &Value) -> Value {
    let model = |m: &Value| {
        let efforts: Vec<&Value> = m["supportedReasoningEfforts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| &e["reasoningEffort"])
            .collect();
        json!({ "value": m["model"], "displayName": m["displayName"], "description": m["description"],
            "supportedEffortLevels": efforts })
    };
    let shown = || {
        list["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["hidden"] != true)
    };
    // Codex's own choice first: the one it recommends, unless the user's config.toml names another.
    let default = shown().find(|m| m["isDefault"] == true).map(|m| {
        let mut d = model(m);
        d["value"] = "default".into();
        d["resolvedModel"] = m["model"].clone();
        d["displayName"] = "Default".into();
        d
    });
    let models: Vec<Value> = default.into_iter().chain(shown().map(model)).collect();
    json!({ "models": models, "commands": [], "engine": Engine::ChatGpt.id() })
}

/// A block of an MCP tool's answer, as Claude Code writes it.
fn content_block(b: &Value) -> Value {
    if b["type"] == "image" {
        return json!({ "type": "image",
            "source": { "type": "base64", "media_type": b["mimeType"], "data": b["data"] } });
    }
    b.clone()
}

/// The command inside the shell that runs it (`/bin/bash -lc 'ls'`), and the tool it is shown as. A line this cannot
/// take apart for certain is shown whole: it is what the user allows.
fn unwrapped(line: &str) -> (&'static str, String) {
    let whole = ("Bash", line.to_owned());
    let Some(words) = split(line) else {
        return whole;
    };
    let [shell, flags @ .., last, command] = words.as_slice() else {
        return whole;
    };
    let name = shell
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    match name {
        "bash" | "sh" | "zsh" if flags.is_empty() && matches!(last.as_str(), "-lc" | "-c") => {
            ("Bash", command.clone())
        }
        "powershell" | "pwsh"
            if last == "-Command" && flags.iter().all(|f| f == "-NoProfile" || f == "-NoLogo") =>
        {
            ("PowerShell", command.clone())
        }
        _ => whole,
    }
}

/// A command line's words, as a POSIX shell takes them (how Codex writes them); None when a quote is left open or
/// it is more than words.
fn split(line: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => w.push(c),
                    }
                }
            }
            '"' => {
                let w = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            c @ ('"' | '\\' | '$' | '`') => w.push(c),
                            c => w.extend(['\\', c]),
                        },
                        c => w.push(c),
                    }
                }
            }
            '\\' => word.get_or_insert_default().push(chars.next()?),
            c if c.is_whitespace() => words.extend(word.take()),
            ';' | '&' | '|' | '<' | '>' | '(' | ')' | '$' | '`' => return None,
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Some(words)
}

/// A piece of a unified diff: where it starts in the file as it is after, and its lines with their marks.
#[derive(Debug, PartialEq)]
struct Hunk {
    old_start: usize,
    new_start: usize,
    lines: Vec<(char, String)>,
    /// The last line it takes away ended the file without a line end.
    unended: bool,
}

impl Hunk {
    /// The lines of one side: '-' before, '+' after.
    fn side(&self, mark: char) -> Vec<&str> {
        self.lines
            .iter()
            .filter(|l| l.0 == ' ' || l.0 == mark)
            .map(|l| l.1.as_str())
            .collect()
    }
}

fn hunks(diff: &str) -> Vec<Hunk> {
    let mut out: Vec<Hunk> = Vec::new();
    for line in diff.split('\n') {
        if let Some(head) = line.strip_prefix("@@ ") {
            let start = |mark: char| {
                head.split(' ')
                    .find_map(|p| p.strip_prefix(mark))
                    .and_then(|p| p.split(',').next()?.parse().ok())
                    .unwrap_or(0)
            };
            out.push(Hunk {
                old_start: start('-'),
                new_start: start('+'),
                lines: Vec::new(),
                unended: false,
            });
        } else if line.starts_with('\\')
            && let Some(hunk) = out.last_mut()
        {
            hunk.unended |= hunk.lines.last().is_some_and(|l| l.0 == '-');
        } else if let Some(hunk) = out.last_mut()
            && let Some(mark @ (' ' | '-' | '+')) = line.chars().next()
        {
            hunk.lines.push((mark, line[1..].to_owned()));
        }
    }
    out
}

/// What a file held before a change that may have been made already, from what it holds now.
fn before(change: &Value, now: Option<Vec<u8>>) -> Before {
    let diff = text(change, "diff");
    match (change["kind"]["type"].as_str(), now) {
        // A new file: what is there now is it, unless it says something else.
        (Some("add"), Some(now)) if now != diff.as_bytes() => Before::Was(now),
        (Some("add"), _) => Before::Missing,
        (Some("delete"), Some(now)) => Before::Was(now),
        (Some("delete"), None) => Before::Was(diff.into_bytes()),
        (_, Some(now)) => match String::from_utf8(now) {
            Ok(now) => undone(&hunks(&diff), &now),
            Err(_) => Before::Unknown,
        },
        // Moved away already.
        (_, None) => Before::Unknown,
    }
}

/// `now` with the hunks undone where they are in it, or as it is where they are not yet.
fn undone(hunks: &[Hunk], now: &str) -> Before {
    let bare = |l: &str| l.trim_end_matches(['\n', '\r']).to_owned();
    let lines: Vec<&str> = now.split_inclusive('\n').collect();
    let at = |start: usize, side: &[&str]| {
        // A side with no lines names the line before it.
        let from = if side.is_empty() {
            start
        } else {
            start.saturating_sub(1)
        };
        let there = lines
            .get(from..from + side.len())
            .is_some_and(|l| l.iter().zip(side).all(|(a, b)| bare(a) == bare(b)));
        there.then_some(from)
    };
    // The old lines all where they were, and not the new ones: not changed yet.
    let changed = hunks
        .iter()
        .all(|h| at(h.new_start, &h.side('+')).is_some());
    let unchanged = hunks
        .iter()
        .all(|h| at(h.old_start, &h.side('-')).is_some());
    if hunks.is_empty() || (changed && unchanged) || !(changed || unchanged) {
        return Before::Unknown;
    }
    if unchanged {
        return Before::Was(now.as_bytes().to_vec());
    }
    let end = if now.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::new();
    let mut next = 0;
    for hunk in hunks {
        let Some(from) = at(hunk.new_start, &hunk.side('+')) else {
            return Before::Unknown;
        };
        if from < next {
            return Before::Unknown;
        }
        out.extend(lines[next..from].iter().copied());
        next = from;
        let last = hunk.lines.iter().rposition(|l| l.0 == '-');
        for (i, (mark, line)) in hunk.lines.iter().enumerate() {
            match mark {
                ' ' => {
                    out.push_str(lines[next]);
                    next += 1;
                }
                '+' => next += 1,
                _ => {
                    out.push_str(line.trim_end_matches('\r'));
                    if !(hunk.unended && last == Some(i)) {
                        out.push_str(end);
                    }
                }
            }
        }
    }
    out.extend(lines[next..].iter().copied());
    Before::Was(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::super::{
        engine::{
            Server,
            tests::{answer, asked, shown, to_program, user},
        },
        transcript::{ChatItem, ToolStatus},
    };
    use super::*;

    fn start(mode: &str, cwd: &Path) -> Start {
        Start {
            cwd: cwd.to_owned(),
            add_dir: None,
            model: String::new(),
            effort: String::new(),
            mode: mode.into(),
            servers: vec![Server {
                name: "studio".into(),
                command: "studio.exe".into(),
                args: vec!["mcp".into()],
                env: vec!["TOKEN".into()],
            }],
            allowed: vec!["mcp__studio__look_state".into()],
            secrets: [("TOKEN".to_owned(), "s3".to_owned())].into(),
            resume: None,
            instructions: "Reply well.".into(),
            trusted: true,
        }
    }

    fn signed_in(c: &mut Codex) -> Vec<Event> {
        c.received(&json!({ "id": 1, "result": {} }));
        c.received(&json!({ "id": 2, "result": { "account": { "type": "chatgpt" }, "requiresOpenaiAuth": true } }))
    }

    /// Signed in, with a thread, and a message sent.
    fn working(mode: &str, cwd: &Path) -> Codex {
        let mut c = Codex::new(start(mode, cwd));
        c.begin();
        signed_in(&mut c);
        c.received(&json!({ "id": 5, "result": { "thread": { "id": "t1" }, "model": "gpt" } }));
        assert_eq!(
            to_program(&c.sent(&user("hello")))[0]["method"],
            "turn/start"
        );
        c.received(&json!({ "id": 6, "result": { "turn": { "id": "u1" } } }));
        c
    }

    fn told(method: &str, mut params: Value) -> Value {
        params["threadId"] = "t1".into();
        json!({ "method": method, "params": params })
    }

    fn interrupt() -> Value {
        json!({ "type": "control_request", "request_id": "i", "request": { "subtype": "interrupt" } })
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cds-codex-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn begins_a_thread_and_then_sends_the_message() {
        let mut c = Codex::new(start("ask", Path::new("/p")));
        assert_eq!(to_program(&c.begin())[0]["method"], "initialize");
        assert!(
            c.sent(&user("hello")).is_empty(),
            "nothing to send it to yet"
        );
        let thread = to_program(&signed_in(&mut c)).remove(0);
        let p = &thread["params"];
        assert_eq!(thread["method"], "thread/start");
        // A writable one is written into the user's config.toml as trusted.
        assert_eq!(
            (&p["sandbox"], &p["approvalPolicy"]),
            (&json!("read-only"), &json!("untrusted"))
        );
        let server = &p["config"]["mcp_servers.studio"];
        assert_eq!(server["env_vars"], json!(["TOKEN"]));
        assert_eq!(server["tools"]["look_state"]["approval_mode"], "approve");
        assert!(
            !thread.to_string().contains("s3"),
            "the token is not written"
        );
        let turn =
            to_program(&c.received(
                &json!({ "id": 5, "result": { "thread": { "id": "t1" }, "model": "gpt" } }),
            ));
        assert_eq!(turn[0]["method"], "turn/start");
        assert_eq!(turn[0]["params"]["input"][0]["text"], "hello");
        assert_eq!(turn[0]["params"]["sandboxPolicy"]["type"], "workspaceWrite");
    }

    #[test]
    fn a_chat_gone_on_with_gets_codexs_own_model_back() {
        let mut s = start("ask", Path::new("/p"));
        s.resume = Some("old".into());
        let mut c = Codex::new(s);
        c.sent(&user("go on"));
        assert!(
            to_program(&signed_in(&mut c)).is_empty(),
            "its model is not known yet"
        );
        c.received(
            &json!({ "id": 3, "result": { "data": [{ "model": "gpt-a", "isDefault": true }] } }),
        );
        let resume =
            to_program(&c.received(&json!({ "id": 4, "result": { "config": { "model": null } } })));
        assert_eq!(resume[0]["method"], "thread/resume");
        assert_eq!(
            (
                &resume[0]["params"]["threadId"],
                &resume[0]["params"]["model"]
            ),
            (&json!("old"), &json!("gpt-a"))
        );
        let lost = c.received(
            &json!({ "id": 5, "error": { "code": -32600, "message": "no rollout found" } }),
        );
        assert!(
            lost.iter()
                .any(|e| matches!(e, Event::Line(l) if l["errors"][0].as_str()
            .is_some_and(|e| e.starts_with(super::super::session::NO_CONVERSATION))))
        );
    }

    #[test]
    fn signed_out_it_says_where_to_sign_in() {
        let mut c = Codex::new(start("ask", Path::new("/p")));
        c.sent(&user("hello"));
        c.received(&json!({ "id": 1, "result": {} }));
        let events = c.received(
            &json!({ "id": 2, "result": { "account": null, "requiresOpenaiAuth": true } }),
        );
        assert!(matches!(events[0], Event::Stop));
        assert!(matches!(shown(&events).items.last(),
            Some(ChatItem::Result { is_error: true, text: Some(t), .. }) if t.contains("Accounts")));
        // A provider of the user's own needs none.
        assert!(!signed_out(
            &json!({ "account": null, "requiresOpenaiAuth": false })
        ));
    }

    #[test]
    fn shows_what_it_says_and_does() {
        let mut c = working("ask", Path::new("/p"));
        let command = |status: &str, code: Value| {
            json!({ "item": { "type": "commandExecution", "id": "c1", "command": "/bin/bash -lc 'cat a.txt'", "cwd": "/p",
                "status": status, "aggregatedOutput": "one\n", "exitCode": code } })
        };
        let mut events = Vec::new();
        for m in [
            told(
                "item/agentMessage/delta",
                json!({ "itemId": "m1", "delta": "I lo" }),
            ),
            told(
                "item/completed",
                json!({ "item": { "type": "agentMessage", "id": "m1", "text": "I look." } }),
            ),
            told("item/started", command("inProgress", Value::Null)),
            told("item/completed", command("failed", json!(2))),
            told(
                "thread/tokenUsage/updated",
                json!({ "turnId": "before", "tokenUsage": { "modelContextWindow": 272_000,
                "last": { "inputTokens": 900, "cachedInputTokens": 300, "outputTokens": 40 } } }),
            ),
            told(
                "thread/tokenUsage/updated",
                json!({ "turnId": "u1", "tokenUsage": { "modelContextWindow": 272_000,
                "last": { "inputTokens": 900, "cachedInputTokens": 300, "outputTokens": 40 } } }),
            ),
            told(
                "turn/completed",
                json!({ "turn": { "id": "u1", "status": "completed", "durationMs": 5 } }),
            ),
        ] {
            events.extend(c.received(&m));
        }
        let t = shown(&events);
        assert!(matches!(&t.items[0], ChatItem::Text { text, .. } if text == "I look."));
        let ChatItem::Tool {
            name,
            input,
            status,
            result,
            ..
        } = &t.items[1]
        else {
            panic!("no tool");
        };
        assert_eq!(
            (name.as_str(), input),
            ("Bash", &json!({ "command": "cat a.txt" }))
        );
        assert_eq!(*status, ToolStatus::Error);
        assert_eq!(result.as_deref(), Some("one\n(exit code 2)"));
        let Some(ChatItem::Result {
            is_error: false,
            input_tokens,
            tokens,
            ..
        }) = t.items.last()
        else {
            panic!("no result");
        };
        assert_eq!(
            (*input_tokens, tokens.context_window),
            (Some(900), Some(272_000))
        );
    }

    #[test]
    fn asks_before_a_command_and_answers_it() {
        let ask = |mode: &str, more: Value| {
            let mut c = working(mode, Path::new("/p"));
            let mut p =
                json!({ "itemId": "c1", "command": "/bin/bash -lc 'npm test'", "cwd": "/p" });
            p.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            let mut m = told("item/commandExecution/requestApproval", p);
            m["id"] = 0.into();
            let events = c.received(&m);
            (c, events)
        };
        for (allow, decision) in [(true, "accept"), (false, "decline")] {
            let (mut c, events) = ask("ask", json!({}));
            let (id, tool, input) = asked(&events).remove(0);
            assert_eq!(
                (tool.as_str(), input),
                ("Bash", json!({ "command": "npm test" }))
            );
            let reply = to_program(&c.sent(&answer(&id, allow)));
            assert_eq!(
                reply[0],
                json!({ "id": 0, "result": { "decision": decision } })
            );
        }
        // Beyond the sandbox: no earlier answer covers it.
        for (mode, more) in [
            ("auto", json!({})),
            (
                "ask",
                json!({ "networkApprovalContext": { "host": "x.y" } }),
            ),
        ] {
            let (_, _, input) = asked(&ask(mode, more).1).remove(0);
            assert_eq!(input["dangerouslyDisableSandbox"], true);
            assert_eq!(allowed::key("Bash", &input, Path::new("/p")), None);
        }
        let (_, events) = ask("plan", json!({}));
        assert_eq!(to_program(&events)[0]["result"]["decision"], "decline");
    }

    #[test]
    fn an_edit_is_asked_about_kept_and_shown() {
        let dir = temp("edit");
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        let change = |file: &str, status: &str| {
            json!({ "item": { "type": "fileChange", "id": "f1", "status": status, "changes": [
                { "path": dir.join(file), "kind": { "type": "update", "move_path": null }, "diff": "@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n" }] } })
        };
        let approval = || {
            let mut m = told("item/fileChange/requestApproval", json!({ "itemId": "f1" }));
            m["id"] = 3.into();
            m
        };
        let mut c = working("ask", &dir);
        let events = c.received(&told("item/started", change("a.txt", "inProgress")));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Snapshot(_, Before::Was(b)) if b == b"one\ntwo\n"))
        );
        let ask = asked(&c.received(&approval())).remove(0);
        assert_eq!(
            ask.2["edits"][0],
            json!({ "old_string": "one\ntwo", "new_string": "one\nTWO" })
        );
        let done = c.received(&told("item/completed", change("a.txt", "completed")));
        assert!(
            matches!(&shown(&done).items[0], ChatItem::Tool { name, status: ToolStatus::Done, .. } if name == "MultiEdit")
        );

        // Files of the project go unasked in acceptEdits; what says how programs run does not.
        for (file, unasked) in [("a.txt", true), (".codex/config.toml", false)] {
            let mut c = working("acceptEdits", &dir);
            c.received(&told("item/started", change(file, "inProgress")));
            let events = c.received(&approval());
            assert_eq!(!to_program(&events).is_empty(), unasked, "{file}");
        }
        // Nothing is allowed that it did not say.
        let events = working("acceptEdits", &dir).received(&approval());
        assert_eq!(to_program(&events)[0]["result"]["decision"], "decline");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_write_to_the_game_keeps_its_state_and_asks() {
        let ask = |mode: &str| {
            let mut c = working(mode, Path::new("/p"));
            let mut m = told(
                "mcpServer/elicitation/request",
                json!({ "serverName": "studio", "_meta": {
                "codex_approval_kind": "mcp_tool_call", "tool_name": "memory_patch", "tool_params": { "address": "0x10" } } }),
            );
            m["id"] = 1.into();
            let events = c.received(&m);
            (c, events)
        };
        let (mut c, events) = ask("auto");
        let Event::Line(hook) = &events[0] else {
            panic!()
        };
        assert_eq!(hook["request"]["subtype"], "hook_callback");
        let id = text(hook, "request_id");
        let kept =
            json!({ "type": "control_response", "response": { "request_id": id, "response": {} } });
        let ask_id = asked(&c.sent(&kept)).remove(0).0;
        let reply = to_program(&c.sent(&answer(&ask_id, true)));
        assert_eq!(reply[0]["result"]["action"], "accept");
        assert_eq!(to_program(&ask("plan").1)[0]["result"]["action"], "decline");
    }

    #[test]
    fn a_stop_reaches_the_turn_even_before_its_id_does() {
        let mut c = Codex::new(start("ask", Path::new("/p")));
        signed_in(&mut c);
        c.received(&json!({ "id": 5, "result": { "thread": { "id": "t1" } } }));
        c.sent(&user("hello"));
        assert!(c.sent(&interrupt()).is_empty());
        let stop =
            to_program(&c.received(&json!({ "id": 6, "result": { "turn": { "id": "u1" } } })));
        assert_eq!(
            (&stop[0]["method"], &stop[0]["params"]["turnId"]),
            (&json!("turn/interrupt"), &json!("u1"))
        );
        let end = c.received(&told(
            "turn/completed",
            json!({ "turn": { "status": "interrupted" } }),
        ));
        assert!(matches!(
            shown(&end).items.last(),
            Some(ChatItem::Result { is_error: true, .. })
        ));
    }

    #[test]
    fn a_command_is_shown_without_its_shell() {
        assert_eq!(
            unwrapped("/bin/bash -lc 'a && b'"),
            ("Bash", "a && b".into())
        );
        assert_eq!(
            unwrapped(r#""C:\\Windows\\powershell.exe" -NoProfile -Command 'Get-Item x'"#),
            ("PowerShell", "Get-Item x".into())
        );
        // What it cannot take apart for certain is shown whole.
        for whole in [
            "bash -lc 'a' 'b'",
            "bash -lc 'a'; rm b",
            "bash --rcfile x -c a",
            "ls 'a",
        ] {
            assert_eq!(unwrapped(whole), ("Bash", whole.into()));
        }
    }

    #[test]
    fn works_out_what_a_file_held() {
        let h = |d: &str| hunks(d);
        let was = |s: &str| Before::Was(s.as_bytes().to_vec());
        let diff = "@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n";
        assert_eq!(
            undone(&h(diff), "one\nTWO\nthree\n"),
            was("one\ntwo\nthree\n")
        );
        assert_eq!(
            undone(&h(diff), "one\r\nTWO\r\nthree\r\n"),
            was("one\r\ntwo\r\nthree\r\n")
        );
        assert_eq!(
            undone(&h(diff), "one\ntwo\nthree\n"),
            was("one\ntwo\nthree\n"),
            "not made yet"
        );
        assert_eq!(undone(&h(diff), "else\n"), Before::Unknown);
        let two = "@@ -1 +1,2 @@\n+zero\n one\n@@ -3,2 +4 @@\n three\n-four\n\\ No newline at end of file\n";
        assert_eq!(
            undone(&h(two), "zero\none\ntwo\nthree\n"),
            was("one\ntwo\nthree\nfour")
        );
    }
}
