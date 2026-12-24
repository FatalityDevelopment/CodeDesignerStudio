//! Gemini in the chat: Gemini CLI over the Agent Client Protocol (`gemini --acp`, JSON-RPC 2.0 a line at a time), with
//! a Gemini API key kept in Accounts or the sign-in Gemini CLI has itself. This translates between it and the chat
//! (`engine.rs`).
//!
//! Gemini CLI asks before edits, commands and MCP tools (`default`), edits without asking (`autoEdit`: the chat's
//! acceptEdits and auto) or only plans (`plan`). Its `yolo`, which asks about nothing, is never used: it would write to
//! the running game unasked. It has us write the files it edits, so each is saved for Undo exactly as it was.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{
    allowed, edits,
    engine::{
        Asks, Before, Call, Engine, Event, Sent, Start, Used, line_capabilities, line_context,
        line_init, line_lost, line_more, line_refused, line_result, line_text, line_tool,
        line_tool_result, read_sent, text,
    },
};

/// Our requests, by id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Request {
    Initialize = 1,
    Session,
    Mode,
    Model,
    Prompt,
}

impl Request {
    const ALL: [Request; 5] = [
        Request::Initialize,
        Request::Session,
        Request::Mode,
        Request::Model,
        Request::Prompt,
    ];
}

/// What of Gemini CLI's waits for the user.
enum Kind {
    /// A permission: the answers it takes to allow it once and to decline it (None: the call is cancelled), and the
    /// file it would write.
    Permission {
        allow: String,
        reject: Option<String>,
        file: Option<String>,
    },
    /// A file to write that nobody was asked about, though they should be.
    Write(PathBuf, String),
}

pub struct Gemini {
    start: Start,
    session: Option<String>,
    /// An old conversation is told again as it is loaded: the chat has it.
    loading: bool,
    busy: bool,
    /// When the turn began.
    began: std::time::Instant,
    pending: Option<(String, Vec<(String, String)>)>,
    /// The instructions went with an earlier message.
    instructed: bool,
    asked_models: Option<String>,
    models: Option<Value>,
    asks: Asks<Kind>,
    /// Files the user allowed it to write, until they are.
    writable: Vec<PathBuf>,
    /// It is in the mode the chat chose.
    in_mode: bool,
    /// The message being written: whether it is thinking, and its number.
    writing: Option<(bool, u64)>,
    messages: u64,
    /// When it began, which tells its messages from an earlier run's.
    run: u128,
    /// The calls of MCP tools, by id: what they were asked about as.
    named: Vec<(String, String, Value)>,
    window: Option<u64>,
}

impl Gemini {
    pub fn new(start: Start) -> Self {
        Self {
            instructed: start.resume.is_some(),
            start,
            session: None,
            loading: false,
            busy: false,
            began: std::time::Instant::now(),
            pending: None,
            asked_models: None,
            models: None,
            asks: Asks::default(),
            writable: Vec::new(),
            in_mode: false,
            writing: None,
            messages: 0,
            run: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0),
            named: Vec::new(),
            window: None,
        }
    }

    pub fn begin(&mut self) -> Vec<Event> {
        vec![request(
            Request::Initialize,
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": { "fs": { "readTextFile": false, "writeTextFile": true }, "terminal": false },
                "clientInfo": { "name": "code-designer-studio", "title": "Code Designer Studio", "version": env!("CARGO_PKG_VERSION") },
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
                self.began = std::time::Instant::now();
                self.pending = Some((words, pictures));
                self.go_on()
            }
            Sent::Interrupt => {
                if self.pending.take().is_some() {
                    return self.end(Some("Stopped before it began."), Used::default());
                }
                let Some(session) = self.session.clone().filter(|_| self.busy) else {
                    return Vec::new();
                };
                let mut events = self.withdraw();
                events.push(Event::ToProgram(
                    json!({ "jsonrpc": "2.0", "method": "session/cancel",
                    "params": { "sessionId": session } }),
                ));
                events
            }
            Sent::Question(id) => vec![line_refused(
                &id,
                "Only Claude Code reports this.".to_owned(),
            )],
            Sent::Answer(id, response) => {
                let (mut events, done) = self.asks.answered(&id, &response);
                if let Some((rpc, kind, answer)) = done {
                    let allowed = answer.is_some();
                    match kind {
                        Kind::Permission { allow, file, .. } if allowed => {
                            self.writable.extend(file.map(PathBuf::from));
                            events.push(permission(&rpc, Some(allow)));
                        }
                        Kind::Write(path, content) if allowed => {
                            events.extend(write_file(&rpc, path, &content));
                        }
                        kind => events.push(declined(&rpc, kind)),
                    }
                }
                events
            }
            Sent::Other => Vec::new(),
        }
    }

    fn go_on(&mut self) -> Vec<Event> {
        let Some(session) = self.session.clone().filter(|_| self.in_mode) else {
            return Vec::new();
        };
        let Some((words, pictures)) = self.pending.take() else {
            return Vec::new();
        };
        if words.split_whitespace().next() == Some("/compact") {
            return self.end(
                Some("Gemini CLI summarises a conversation by itself when its context fills up; it cannot be asked to here."),
                Used::default(),
            );
        }
        let mut prompt: Vec<Value> = Vec::new();
        // Its own commands are told by how the message begins.
        if !std::mem::replace(&mut self.instructed, true) && !words.starts_with('/') {
            prompt.push(json!({ "type": "text",
                "text": format!("<instructions>\n{}\n</instructions>\n\n", self.start.instructions) }));
        }
        prompt.extend(
            pictures
                .iter()
                .map(|(media, data)| json!({ "type": "image", "mimeType": media, "data": data })),
        );
        if !words.is_empty() {
            prompt.push(json!({ "type": "text", "text": words }));
        }
        vec![request(
            Request::Prompt,
            "session/prompt",
            json!({ "sessionId": session, "prompt": prompt }),
        )]
    }

    fn open(&self) -> Event {
        let servers: Vec<Value> = self
            .start
            .servers
            .iter()
            .map(|s| {
                // Said over its input, which no other program can read (its command line they could).
                let env: Vec<Value> = s
                    .env
                    .iter()
                    .filter_map(|k| Some(json!({ "name": k, "value": self.start.secrets.get(k)? })))
                    .collect();
                json!({ "name": s.name, "command": s.command, "args": s.args, "env": env })
            })
            .collect();
        let mut params = json!({ "cwd": self.start.cwd, "mcpServers": servers });
        match &self.start.resume {
            Some(id) => {
                params["sessionId"] = id.clone().into();
                request(Request::Session, "session/load", params)
            }
            None => request(Request::Session, "session/new", params),
        }
    }

    fn mode(&self) -> &'static str {
        match self.start.mode.as_str() {
            "acceptEdits" | "auto" => "autoEdit",
            "plan" => "plan",
            _ => "default",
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

    /// Nothing waits for the user any more.
    fn withdraw(&mut self) -> Vec<Event> {
        let (mut events, left) = self.asks.end();
        events.extend(left.into_iter().map(|(rpc, kind)| match kind {
            // Cancelled, not answered.
            Kind::Permission { .. } => permission(&rpc, None),
            kind => declined(&rpc, kind),
        }));
        events
    }

    fn end(&mut self, error: Option<&str>, used: Used) -> Vec<Event> {
        let mut events = self.withdraw();
        self.writing = None;
        self.named.clear();
        self.writable.clear();
        self.pending = None;
        if std::mem::take(&mut self.busy) {
            events.push(line_result(
                error,
                Used {
                    window: self.window,
                    ..used
                },
                Some(self.began.elapsed().as_millis() as u64),
            ));
        }
        events
    }

    /// Ends the turn with a problem that a new start may solve.
    fn give_up(&mut self, error: &str) -> Vec<Event> {
        // First, so that a message still in the queue starts it again.
        let mut events = vec![Event::Stop];
        events.extend(self.end(Some(error), Used::default()));
        events
    }

    // ── From Gemini CLI ─────────────────────────────────────────────────────

    pub fn received(&mut self, message: &Value) -> Vec<Event> {
        let p = &message["params"];
        match (message["method"].as_str(), message.get("id")) {
            (Some("session/update"), _) if self.loading => Vec::new(),
            (Some("session/update"), _) => self.update(&p["update"]),
            (Some("session/request_permission"), Some(id)) => self.asked(id, p),
            (Some("fs/write_text_file"), Some(id)) => self.write_asked(id, p),
            (Some(method), Some(id)) => vec![Event::ToProgram(json!({ "jsonrpc": "2.0", "id": id,
                "error": { "code": -32601, "message": format!("{method} is not supported") } }))],
            (None, Some(id)) => {
                let Some(request) = Request::ALL
                    .into_iter()
                    .find(|r| Some(*r as u64) == id.as_u64())
                else {
                    return Vec::new();
                };
                match message.get("error") {
                    Some(e) => self.failed(request, e),
                    None => self.answered(request, &message["result"]),
                }
            }
            _ => Vec::new(),
        }
    }

    fn answered(&mut self, to: Request, result: &Value) -> Vec<Event> {
        match to {
            Request::Initialize => {
                self.loading = self.start.resume.is_some();
                vec![self.open()]
            }
            Request::Session => {
                self.loading = false;
                let id = match &self.start.resume {
                    Some(id) => id.clone(),
                    None => text(result, "sessionId"),
                };
                self.session = Some(id.clone());
                self.models = Some(capabilities(&result["models"]));
                let current = text(&result["models"], "currentModelId");
                let model = match self.start.model.as_str() {
                    "" => &current,
                    chosen => chosen,
                };
                let servers: Vec<(String, String)> = self
                    .start
                    .servers
                    .iter()
                    .filter(|_| self.start.trusted)
                    .map(|s| (s.name.clone(), "connected".into()))
                    .collect();
                let mut events = vec![line_init(&id, model, &servers)];
                if *model != current {
                    events.push(request(
                        Request::Model,
                        "session/set_model",
                        json!({ "sessionId": id, "modelId": model }),
                    ));
                }
                self.in_mode = result["modes"]["currentModeId"] == self.mode();
                if !self.in_mode {
                    events.push(request(
                        Request::Mode,
                        "session/set_mode",
                        json!({ "sessionId": id, "modeId": self.mode() }),
                    ));
                }
                events.extend(self.tell_models());
                events.extend(self.go_on());
                events
            }
            // Only now, so that nothing runs in another mode than the chosen one.
            Request::Mode => {
                self.in_mode = true;
                self.go_on()
            }
            Request::Model => Vec::new(),
            Request::Prompt => {
                let n = |k: &str| result["usage"][k].as_u64().unwrap_or(0);
                let used = Used {
                    input: n("inputTokens"),
                    cached: n("cachedReadTokens"),
                    output: n("outputTokens"),
                    window: None,
                };
                let error = match result["stopReason"].as_str() {
                    Some("cancelled") => Some("The turn was stopped."),
                    Some("max_tokens") => Some("Its answer reached the most a reply may hold."),
                    Some("max_turn_requests") => {
                        Some("It reached the most requests a turn may make.")
                    }
                    Some("refusal") => Some("Gemini declined to answer this."),
                    _ => None,
                };
                self.end(error, used)
            }
        }
    }

    fn failed(&mut self, to: Request, error: &Value) -> Vec<Event> {
        let mut why = text(error, "message");
        if let Some(more) = error["data"]["details"].as_str().or(error["data"].as_str())
            && !why.contains(more)
        {
            why = format!("{why}: {more}");
        }
        let signed_out = error["code"] == -32000;
        if signed_out {
            why = format!("{why}\n{SIGNED_OUT}");
        }
        match to {
            Request::Session if !signed_out && self.start.resume.is_some() => {
                let id = self.start.resume.take().unwrap_or_default();
                vec![Event::Log(format!("Gemini CLI: {why}")), line_lost(&id)]
            }
            Request::Initialize | Request::Session => self.give_up(&why),
            // It goes on in the mode it is in, which asks about more.
            Request::Mode if self.mode() == "autoEdit" => {
                self.in_mode = true;
                let mut events = vec![Event::Notice(
                    false,
                    format!("Gemini CLI still asks before each edit: {why}"),
                )];
                events.extend(self.go_on());
                events
            }
            // Without it, it could change things.
            Request::Mode => self.give_up(&format!(
                "Gemini CLI did not take the mode {}: {why}",
                self.mode()
            )),
            Request::Model => vec![Event::Notice(
                true,
                format!(
                    "Gemini CLI did not take the model {}: {why}",
                    self.start.model
                ),
            )],
            Request::Prompt => {
                if signed_out {
                    return self.give_up(&why);
                }
                self.end(Some(&why), Used::default())
            }
        }
    }

    /// A piece of what it says or thinks: more of the message being written, or a new one.
    fn write(&mut self, thinking: bool, p: &Value) -> Vec<Event> {
        let words = p["content"]["text"].as_str().unwrap_or_default();
        // It tells of its mode as if it had said it.
        if words.is_empty() || words.starts_with("[MODE_UPDATE]") {
            return Vec::new();
        }
        // Ids stay apart from those of an earlier run of the same conversation.
        let key = |n: u64| format!("gemini-{:x}-{n}", self.run);
        match self.writing {
            Some((as_was, n)) if as_was == thinking => {
                // It begins again after a failure.
                if p["_meta"]["reset"] == true {
                    return line_text(&key(n), 0, thinking, words, None).into();
                }
                line_more(&key(n), 0, thinking, words, None).into()
            }
            _ => {
                self.messages += 1;
                self.writing = Some((thinking, self.messages));
                line_text(&key(self.messages), 0, thinking, words, None).into()
            }
        }
    }

    fn update(&mut self, u: &Value) -> Vec<Event> {
        match u["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => self.write(false, u),
            Some("agent_thought_chunk") => self.write(true, u),
            Some("tool_call" | "tool_call_update") => {
                self.writing = None;
                let id = text(u, "toolCallId");
                let mut events = Vec::new();
                // A declined call is told of without its title.
                if u["title"].is_string() {
                    let (tool, input) = self.call(&id, u);
                    events.push(line_tool(&id, &tool, input, None));
                }
                let status = u["status"].as_str();
                if matches!(status, Some("completed" | "failed")) {
                    let result = result_of(u);
                    events.push(line_tool_result(
                        &id,
                        result,
                        status == Some("failed"),
                        None,
                    ));
                }
                events
            }
            Some("plan") => {
                self.messages += 1;
                let id = format!("plan-{:x}-{}", self.run, self.messages);
                let todos: Vec<Value> = u["entries"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|e| json!({ "content": e["content"], "status": e["status"] }))
                    .collect();
                vec![
                    line_tool(&id, "TodoWrite", json!({ "todos": todos }), None),
                    line_tool_result(&id, json!(""), false, None),
                ]
            }
            Some("usage_update") => {
                self.window = u["size"].as_u64().or(self.window);
                u["used"].as_u64().map(line_context).into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    /// A call as Claude Code would name it, with what it is given.
    fn call(&self, id: &str, u: &Value) -> (String, Value) {
        if let Some((_, tool, input)) = self.named.iter().find(|n| n.0 == id) {
            return (tool.clone(), input.clone());
        }
        let title = text(u, "title");
        let words: Vec<String> = blocks(u, "content")
            .map(|b| text(&b["content"], "text"))
            .filter(|w| !w.is_empty())
            .collect();
        if let Some(diff) = blocks(u, "diff").next() {
            let (path, old, new) = (
                text(diff, "path"),
                text(diff, "oldText"),
                text(diff, "newText"),
            );
            if diff["_meta"]["kind"] == "add" || old.is_empty() {
                return ("Write".into(), json!({ "file_path": path, "content": new }));
            }
            let (old, new) = around_change(&old, &new);
            return (
                "Edit".into(),
                json!({ "file_path": path, "old_string": old, "new_string": new }),
            );
        }
        let path = u["locations"][0]["path"].as_str();
        // Some models give calls ids of their own; else the id begins with the tool's name.
        let named = id
            .split_once("__")
            .map(|n| n.0)
            .filter(|n| !n.starts_with("mcp_"));
        match (u["kind"].as_str(), path) {
            (Some("execute"), _) => {
                let mut input = json!({ "command": title });
                if u["status"] != "completed" && u["status"] != "failed" && !words.is_empty() {
                    let words = words.join(" ");
                    // Where it runs, when not in the project: part of what is allowed.
                    if words.starts_with('[') && !words.starts_with("[current working directory") {
                        input["command"] = format!("{title} # {words}").into();
                    } else {
                        input["description"] = words.into();
                    }
                }
                ("Bash".into(), input)
            }
            (Some("read"), Some(path)) => ("Read".into(), json!({ "file_path": path })),
            (Some("search"), _) if named == Some("glob") => {
                ("Glob".into(), json!({ "pattern": title }))
            }
            (Some("search"), _) if named != Some("google_web_search") => {
                ("Grep".into(), json!({ "pattern": title }))
            }
            _ => {
                if let Some(tool) = self.server_tool(id, &title) {
                    return (tool, arguments(&title));
                }
                let mut input = json!({ "request": title });
                if u["status"] == "pending" && !words.is_empty() {
                    input["description"] = words.join(" ").into();
                }
                let name = named.or(title.split(['(', ':']).next()).unwrap_or("tool");
                (name.to_owned(), input)
            }
        }
    }

    /// The MCP tool a call is of, when its id or its title (`tool(a: 1)`) says so.
    fn server_tool(&self, id: &str, title: &str) -> Option<String> {
        let by_id = id
            .strip_prefix("mcp_")
            .and_then(|rest| rest.split_once("__"))
            .and_then(|(name, _)| {
                self.start.servers.iter().find_map(|s| {
                    let tool = name.strip_prefix(&s.name)?.strip_prefix('_')?;
                    Some(format!("mcp__{}__{tool}", s.name))
                })
            });
        by_id.or_else(|| {
            let tool = title.split('(').next()?;
            self.start
                .allowed
                .iter()
                .find(|a| a.rsplit("__").next() == Some(tool))
                .cloned()
        })
    }

    /// It has a file written. It asked for a permission first, unless its mode lets it edit: then only the project's
    /// own files go unasked, as with Claude Code.
    fn write_asked(&mut self, rpc: &Value, p: &Value) -> Vec<Event> {
        let (path, content) = (PathBuf::from(text(p, "path")), text(p, "content"));
        let allowed = self.writable.iter().position(|w| edits::same(w, &path));
        if let Some(at) = allowed {
            self.writable.remove(at);
        }
        let input = json!({ "file_path": path.display().to_string(), "content": content });
        // While it plans it writes the plan, in a folder of its own.
        if allowed.is_some()
            || self.mode() != "autoEdit"
            || allowed::key("Write", &input, &self.start.cwd).is_some()
        {
            return write_file(rpc, path, &content);
        }
        let call = Call {
            tool: "Write".into(),
            input,
            id: None,
        };
        self.asks
            .ask(rpc.clone(), Kind::Write(path, content), vec![call])
    }

    fn asked(&mut self, rpc: &Value, p: &Value) -> Vec<Event> {
        self.writing = None;
        let call = &p["toolCall"];
        let id = text(call, "toolCallId");
        let mut events = Vec::new();
        let mcp = &call["_meta"]["gemini-cli"]["mcp"];
        let (tool, input) = match (mcp["server_name"].as_str(), mcp["tool_name"].as_str()) {
            (Some(server), Some(tool)) => {
                let tool = format!("mcp__{server}__{tool}");
                let mut input = arguments(&text(call, "title"));
                let words: Vec<String> = blocks(call, "content")
                    .map(|b| text(&b["content"], "text"))
                    .collect();
                if !words.is_empty() {
                    input["description"] = words.join(" ").into();
                }
                self.named.push((id.clone(), tool.clone(), input.clone()));
                events.push(line_tool(&id, &tool, input.clone(), None));
                (tool, input)
            }
            _ => self.call(&id, call),
        };
        let option = |kind: &str| {
            p["options"]
                .as_array()?
                .iter()
                .find(|o| o["kind"] == kind)
                .map(|o| text(o, "optionId"))
        };
        let Some(allow) = option("allow_once") else {
            events.push(permission(rpc, None));
            return events;
        };
        // Studio's tools that only look.
        if self.start.allowed.contains(&tool) {
            events.push(permission(rpc, Some(allow)));
            return events;
        }
        let reject = option("reject_once");
        // A plan changes nothing.
        if self.mode() == "plan" && edits::writes_game(&tool) {
            events.push(permission(rpc, reject));
            return events;
        }
        let kind = Kind::Permission {
            allow,
            reject,
            file: blocks(call, "diff").next().map(|d| text(d, "path")),
        };
        events.extend(self.asks.ask(
            rpc.clone(),
            kind,
            vec![Call {
                tool,
                input,
                id: Some(id),
            }],
        ));
        events
    }
}

const SIGNED_OUT: &str =
    "Gemini CLI has no sign-in it can use: enter a Gemini API key in Accounts, then send again.";

fn request(id: Request, method: &str, params: Value) -> Event {
    Event::ToProgram(
        json!({ "jsonrpc": "2.0", "id": id as u64, "method": method, "params": params }),
    )
}

/// The answer to a permission request; None: cancelled.
fn permission(rpc: &Value, option: Option<String>) -> Event {
    let outcome = match option {
        Some(id) => json!({ "outcome": "selected", "optionId": id }),
        None => json!({ "outcome": "cancelled" }),
    };
    Event::ToProgram(json!({ "jsonrpc": "2.0", "id": rpc, "result": { "outcome": outcome } }))
}

fn declined(rpc: &Value, kind: Kind) -> Event {
    match kind {
        Kind::Permission { reject, .. } => permission(rpc, reject),
        Kind::Write(..) => Event::ToProgram(json!({ "jsonrpc": "2.0", "id": rpc,
            "error": { "code": -32603, "message": "The user declined this change." } })),
    }
}

/// Writes a file for Gemini CLI.
fn write_file(rpc: &Value, path: PathBuf, content: &str) -> Vec<Event> {
    let done = write(&path, content);
    let mut events = Vec::new();
    let answer = match done {
        Ok(before) => {
            events.push(Event::Snapshot(path, before));
            json!({ "jsonrpc": "2.0", "id": rpc, "result": {} })
        }
        Err(e) => {
            json!({ "jsonrpc": "2.0", "id": rpc, "error": { "code": -32603, "message": e } })
        }
    };
    events.push(Event::ToProgram(answer));
    events
}

/// What the file held before.
fn write(path: &Path, content: &str) -> Result<Before, String> {
    if !path.is_absolute() {
        return Err(format!("{} is not an absolute path", path.display()));
    }
    let before = match std::fs::read(path) {
        Ok(bytes) => Before::Was(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Before::Missing,
        Err(_) => Before::Unknown,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, content).map_err(|e| e.to_string())?;
    Ok(before)
}

/// Its models as Claude Code lists its own, for the chat's picker.
pub fn capabilities(models: &Value) -> Value {
    let own = &models["currentModelId"];
    let default = json!({ "value": "default", "resolvedModel": own, "displayName": "Default",
        "description": "Gemini CLI's own choice" });
    let list = models["availableModels"].as_array().into_iter().flatten().map(|m| {
        json!({ "value": m["modelId"], "displayName": m["name"], "description": m["description"] })
    });
    let models: Vec<Value> = std::iter::once(default).chain(list).collect();
    json!({ "models": models, "commands": [], "engine": Engine::Gemini.id() })
}

fn blocks<'a>(u: &'a Value, kind: &'a str) -> impl Iterator<Item = &'a Value> {
    u["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |b| b["type"] == kind)
}

fn result_of(u: &Value) -> Value {
    // Terminal output comes padded to the terminal's width.
    let words: Vec<String> = blocks(u, "content")
        .flat_map(|b| {
            text(&b["content"], "text")
                .lines()
                .map(|l| l.trim_end().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    let mut out = vec![json!({ "type": "text", "text": words.join("\n") })];
    out.extend(
        blocks(u, "content")
            .map(|b| &b["content"])
            .filter(|c| c["type"] == "image")
            .map(|c| {
                json!({ "type": "image", "source": { "type": "base64", "media_type": c["mimeType"], "data": c["data"] } })
            }),
    );
    Value::Array(out)
}

/// The arguments a title tells (`tool(address: 0x10, hex: 00)`): Gemini CLI does not give them otherwise.
fn arguments(title: &str) -> Value {
    let Some(list) = title
        .split_once('(')
        .and_then(|(_, rest)| rest.strip_suffix(')'))
        .filter(|l| !l.is_empty())
    else {
        return json!({});
    };
    let mut out = serde_json::Map::new();
    let named = |part: &str| {
        part.split_once(": ").is_some_and(|(k, _)| {
            !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        })
    };
    let mut last = String::new();
    for part in list.split(", ") {
        if named(part) {
            let (k, v) = part.split_once(": ").unwrap_or_default();
            out.insert(k.to_owned(), json!(v));
            last = k.to_owned();
        } else if let Some(Value::String(v)) = out.get_mut(&last) {
            // A comma in a value.
            v.push_str(", ");
            v.push_str(part);
        } else {
            return json!({ "arguments": list });
        }
    }
    Value::Object(out)
}

/// The changed part of two texts of a whole file, with a few lines around it.
fn around_change(old: &str, new: &str) -> (String, String) {
    const AROUND: usize = 3;
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (from, keep) = (head.saturating_sub(AROUND), tail.saturating_sub(AROUND));
    (
        a[from..a.len() - keep].join("\n"),
        b[from..b.len() - keep].join("\n"),
    )
}

/// Whether Gemini CLI trusts a folder by its own settings (`~/.gemini`), as it works it out itself: None when nothing
/// says. In a folder it does not trust it starts no MCP servers, so it has none of Studio's tools.
pub fn trusted(folder: &Path, home: &Path) -> Option<bool> {
    let config = home.join(".gemini");
    let read = |name: &str| -> Value {
        std::fs::read_to_string(config.join(name))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    };
    if read("settings.json")["security"]["folderTrust"]["enabled"] == false {
        return Some(true);
    }
    trusted_by(&read("trustedFolders.json"), folder)
}

fn trusted_by(rules: &Value, folder: &Path) -> Option<bool> {
    let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_owned());
    let lower = |p: PathBuf| {
        if cfg!(windows) {
            PathBuf::from(p.to_string_lossy().to_lowercase())
        } else {
            p
        }
    };
    let folder = lower(real(folder));
    rules
        .as_object()?
        .iter()
        .filter_map(|(rule, level)| {
            let level = level.as_str()?;
            let path = Path::new(rule);
            let covers = if level == "TRUST_PARENT" {
                path.parent()?
            } else {
                path
            };
            folder
                .starts_with(lower(real(covers)))
                .then_some((rule.len(), level != "DO_NOT_TRUST"))
        })
        .max_by_key(|r| r.0)
        .map(|r| r.1)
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

    fn opened(mode: &str) -> Value {
        json!({ "jsonrpc": "2.0", "id": 2, "result": { "sessionId": "s1", "modes": { "currentModeId": mode },
            "models": { "currentModelId": "auto", "availableModels": [{ "modelId": "auto", "name": "Auto" }] } } })
    }

    /// Greeted, with a conversation, in its mode, and a message sent.
    fn working(mode: &str, cwd: &Path) -> Gemini {
        let mut g = Gemini::new(start(mode, cwd));
        g.begin();
        g.received(&json!({ "id": 1, "result": {} }));
        g.received(&opened(g.mode()));
        assert_eq!(
            to_program(&g.sent(&user("hello")))[0]["method"],
            "session/prompt"
        );
        g
    }

    fn update(u: Value) -> Value {
        json!({ "method": "session/update", "params": { "sessionId": "s1", "update": u } })
    }

    fn permission_for(call: Value) -> Value {
        json!({ "id": 5, "method": "session/request_permission", "params": { "toolCall": call, "options": [
            { "optionId": "proceed_always", "kind": "allow_always" },
            { "optionId": "proceed_once", "kind": "allow_once" },
            { "optionId": "cancel", "kind": "reject_once" }] } })
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cds-gemini-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn begins_in_its_mode_then_sends_the_message() {
        let mut g = Gemini::new(start("auto", Path::new("/p")));
        assert_eq!(to_program(&g.begin())[0]["method"], "initialize");
        assert!(
            g.sent(&user("hello")).is_empty(),
            "nothing to send it to yet"
        );
        let new = to_program(&g.received(&json!({ "id": 1, "result": {} }))).remove(0);
        assert_eq!(new["method"], "session/new");
        assert_eq!(
            new["params"]["mcpServers"],
            json!([{ "name": "studio", "command": "studio.exe", "args": ["mcp"],
                "env": [{ "name": "TOKEN", "value": "s3" }] }])
        );
        let mode = to_program(&g.received(&opened("default")));
        assert_eq!(mode.len(), 1, "the message waits for the mode: {mode:?}");
        // `yolo` would write to the game unasked.
        assert_eq!(mode[0]["params"]["modeId"], "autoEdit");
        let sent = to_program(&g.received(&json!({ "id": 3, "result": {} }))).remove(0);
        let prompt = &sent["params"]["prompt"];
        assert!(prompt[0]["text"].as_str().unwrap().contains("Reply well."));
        assert_eq!(prompt[1]["text"], "hello");
        // Only once.
        g.received(&json!({ "id": 5, "result": { "stopReason": "end_turn" } }));
        let again = to_program(&g.sent(&user("more"))).remove(0);
        assert_eq!(again["params"]["prompt"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn a_plan_that_it_does_not_take_is_not_begun() {
        let mut g = Gemini::new(start("plan", Path::new("/p")));
        g.sent(&user("hello"));
        g.received(&json!({ "id": 1, "result": {} }));
        g.received(&opened("default"));
        let events = g.received(&json!({ "id": 3, "error": { "code": -32603, "message": "no" } }));
        assert!(matches!(events[0], Event::Stop));
        assert!(to_program(&events).is_empty());
        assert!(matches!(
            shown(&events).items.last(),
            Some(ChatItem::Result { is_error: true, .. })
        ));
    }

    #[test]
    fn shows_what_it_says_and_does() {
        let mut g = working("ask", Path::new("/p"));
        let mut events = Vec::new();
        let say = |kind: &str, words: &str| {
            update(json!({ "sessionUpdate": kind, "content": { "type": "text", "text": words } }))
        };
        let shell = |status: &str, words: &str| {
            update(
                json!({ "sessionUpdate": "tool_call", "toolCallId": "run_shell_command__1", "status": status,
                "title": "cat a.txt", "kind": "execute", "locations": [],
                "content": [{ "type": "content", "content": { "type": "text", "text": words } }] }),
            )
        };
        for m in [
            say("agent_thought_chunk", "**Plan**"),
            say("agent_message_chunk", "I "),
            say("agent_message_chunk", "look."),
            shell("in_progress", "[current working directory /p]"),
            shell("completed", "one      \ntwo    "),
            say("agent_message_chunk", "Done."),
            update(json!({ "sessionUpdate": "usage_update", "used": 940, "size": 1_048_576 })),
            json!({ "id": 5, "result": { "stopReason": "end_turn",
                "usage": { "inputTokens": 7200, "outputTokens": 320, "cachedReadTokens": 2400 } } }),
        ] {
            events.extend(g.received(&m));
        }
        let t = shown(&events);
        let texts: Vec<&str> = t
            .items
            .iter()
            .filter_map(|i| match i {
                ChatItem::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(texts, ["I look.", "Done."]);
        let Some(ChatItem::Tool {
            name,
            input,
            status,
            result,
            ..
        }) = t.items.iter().find(|i| matches!(i, ChatItem::Tool { .. }))
        else {
            panic!("no tool");
        };
        assert_eq!(
            (name.as_str(), &input["command"]),
            ("Bash", &json!("cat a.txt"))
        );
        assert_eq!(*status, ToolStatus::Done);
        assert_eq!(result.as_deref(), Some("one\ntwo"));
        let Some(ChatItem::Result {
            is_error: false,
            input_tokens,
            tokens,
            ..
        }) = t.items.last()
        else {
            panic!("no result");
        };
        assert_eq!((*input_tokens, tokens.context), (Some(7200), Some(940)));
    }

    #[test]
    fn asks_before_a_command_and_answers_once() {
        for (allow, option) in [(true, "proceed_once"), (false, "cancel")] {
            let mut g = working("ask", Path::new("/p"));
            let events = g.received(&permission_for(
                json!({ "toolCallId": "x", "status": "pending",
                "title": "rm a", "kind": "execute", "content": [], "locations": [] }),
            ));
            assert!(to_program(&events).is_empty());
            let ask = asked(&events).remove(0);
            assert_eq!(
                (ask.1.as_str(), &ask.2["command"]),
                ("Bash", &json!("rm a"))
            );
            let told = to_program(&g.sent(&answer(&ask.0, allow)));
            assert_eq!(told[0]["id"], 5);
            assert_eq!(told[0]["result"]["outcome"]["optionId"], option);
        }
    }

    #[test]
    fn only_studios_tools_that_look_go_unasked() {
        let call = |tool: &str| {
            permission_for(
                json!({ "toolCallId": "y", "status": "pending", "title": format!("{tool}(address: 0x10)"),
                "kind": "other", "content": [], "locations": [],
                "_meta": { "gemini-cli": { "mcp": { "server_name": "studio", "tool_name": tool } } } }),
            )
        };
        let mut g = working("auto", Path::new("/p"));
        let looked = to_program(&g.received(&call("look_state")));
        assert_eq!(looked[0]["result"]["outcome"]["optionId"], "proceed_once");
        // The game's state is kept first, then it asks.
        let events = g.received(&call("memory_patch"));
        assert!(to_program(&events).is_empty());
        assert!(events.iter().any(|e| matches!(e, Event::Line(l)
            if l["request"]["subtype"] == "hook_callback"
                && l["request"]["input"]["tool_input"]["address"] == "0x10")));
        // A plan changes nothing.
        let mut g = working("plan", Path::new("/p"));
        let told = to_program(&g.received(&call("memory_patch")));
        assert_eq!(told[0]["result"]["outcome"]["optionId"], "cancel");
    }

    #[test]
    fn writes_the_files_it_edits_and_keeps_what_they_held() {
        let dir = temp("write");
        let file = dir.join("a.txt");
        std::fs::write(&file, "one\r\n").unwrap();
        let write = |path: &Path| json!({ "id": 9, "method": "fs/write_text_file", "params": { "path": path, "content": "two" } });
        let mut g = working("auto", &dir);
        let events = g.received(&write(&file));
        assert!(
            matches!(&events[0], Event::Snapshot(p, Before::Was(b)) if *p == file && b == b"one\r\n")
        );
        assert_eq!(to_program(&events)[0]["result"], json!({}));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "two");
        // What says how programs run is asked about, though its mode edits unasked.
        let settings = dir.join(".gemini").join("settings.json");
        let ask = asked(&g.received(&write(&settings))).remove(0);
        assert!(!settings.exists());
        let told = to_program(&g.sent(&answer(&ask.0, false)));
        assert!(told[0]["error"].is_object() && !settings.exists());
        let ask = asked(&g.received(&write(&settings))).remove(0);
        let events = g.sent(&answer(&ask.0, true));
        assert!(matches!(&events[0], Event::Snapshot(_, Before::Missing)));
        assert!(settings.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stop_takes_back_what_it_asked() {
        let mut g = working("ask", Path::new("/p"));
        g.received(&permission_for(
            json!({ "toolCallId": "x", "title": "rm a", "kind": "execute" }),
        ));
        let stop = json!({ "type": "control_request", "request_id": "i", "request": { "subtype": "interrupt" } });
        let told = to_program(&g.sent(&stop));
        assert_eq!(told[0]["result"]["outcome"]["outcome"], "cancelled");
        assert_eq!(told[1]["method"], "session/cancel");
        let end = g.received(&json!({ "id": 5, "result": { "stopReason": "cancelled" } }));
        assert!(matches!(
            shown(&end).items.last(),
            Some(ChatItem::Result { is_error: true, .. })
        ));
    }

    #[test]
    fn an_old_conversation_is_not_told_again() {
        let mut s = start("ask", Path::new("/p"));
        s.resume = Some("old".into());
        let mut g = Gemini::new(s);
        g.sent(&user("go on"));
        let load = to_program(&g.received(&json!({ "id": 1, "result": {} }))).remove(0);
        assert_eq!(
            (&load["method"], &load["params"]["sessionId"]),
            (&json!("session/load"), &json!("old"))
        );
        let told = json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "before" } });
        assert!(g.received(&update(told)).is_empty());
        let lost =
            g.received(&json!({ "id": 2, "error": { "code": -32603, "message": "not found" } }));
        assert!(
            lost.iter()
                .any(|e| matches!(e, Event::Line(l) if l["errors"][0].as_str()
            .is_some_and(|e| e.starts_with(super::super::session::NO_CONVERSATION))))
        );
    }

    #[test]
    fn without_a_sign_in_it_says_where_to_get_one() {
        let mut g = Gemini::new(start("ask", Path::new("/p")));
        g.sent(&user("hello"));
        g.received(&json!({ "id": 1, "result": {} }));
        let events = g.received(
            &json!({ "id": 2, "error": { "code": -32000, "message": "Authentication required" } }),
        );
        assert!(matches!(events[0], Event::Stop));
        assert!(matches!(shown(&events).items.last(),
            Some(ChatItem::Result { is_error: true, text: Some(t), .. }) if t.contains("Accounts")));
    }

    #[test]
    fn reads_arguments_out_of_a_title() {
        assert_eq!(
            arguments("t(address: 0x10, hex: 00)"),
            json!({ "address": "0x10", "hex": "00" })
        );
        assert_eq!(
            arguments("t(text: a, b, n: 1)"),
            json!({ "text": "a, b", "n": "1" })
        );
        assert_eq!(arguments("t"), json!({}));
        assert_eq!(arguments("t(what)"), json!({ "arguments": "what" }));
    }

    #[test]
    fn an_edit_shows_what_changed() {
        let old = "1\n2\n3\n4\n5\n6\n7\n8\n9\n";
        let new = old.replace('5', "five");
        assert_eq!(
            around_change(old, &new),
            (
                "2\n3\n4\n5\n6\n7\n8".into(),
                "2\n3\n4\nfive\n6\n7\n8".into()
            )
        );
        assert_eq!(around_change("a\na\n", "a\n"), ("a\na".into(), "a".into()));
    }

    #[test]
    fn trusts_a_folder_as_gemini_cli_does() {
        let dir = temp("trust");
        let (inner, other) = (dir.join("in"), dir.join("other"));
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let key = |p: &Path| p.display().to_string();
        let mut rules = serde_json::Map::new();
        rules.insert(key(&dir), "TRUST_FOLDER".into());
        rules.insert(key(&inner), "DO_NOT_TRUST".into());
        let rules = Value::Object(rules);
        assert_eq!(trusted_by(&rules, &other), Some(true));
        assert_eq!(trusted_by(&rules, &inner), Some(false));
        assert_eq!(trusted_by(&json!({}), &inner), None);
        assert_eq!(
            trusted_by(&json!({ key(&inner): "TRUST_PARENT" }), &other),
            Some(true)
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
