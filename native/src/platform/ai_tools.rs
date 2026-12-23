//! Tools features give Claude (the old Code Designer bridge's `[CdTool]`s, rebuilt on Studio's own data): each a
//! name, what it does, the JSON schema of its input, whether it only reads or also changes something, and what runs
//! it. The chat's studio MCP server lists them beside its UI tools, so a feature reaches Claude without the chat
//! knowing it; a feature with many tools can register an MCP server of its own for them, which MCP Servers lists and
//! switches apart. A tool answers once, with text (and a picture) or an error, on the UI thread.

use std::rc::Rc;

use gpui_kit::{App, Global};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Risk {
    /// Only looks.
    Read,
    /// Changes Studio's data, the game's memory or files.
    Write,
}

/// The server a tool is on unless it says another.
pub const STUDIO: &str = "studio";

/// What Claude gets back: text, and a picture (a PNG, in base64) where one says more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Answer {
    pub text: String,
    pub png: Option<String>,
}

impl From<String> for Answer {
    fn from(text: String) -> Self {
        Self { text, png: None }
    }
}

/// What a tool answers: the text Claude reads, or why it could not.
pub type Done = Box<dyn FnOnce(Result<String, String>, &mut App)>;
/// The same, for tools that may answer with a picture.
pub type Answered = Box<dyn FnOnce(Result<Answer, String>, &mut App)>;
pub type Run = Rc<dyn Fn(Value, &mut App, Answered)>;

#[derive(Clone)]
pub struct AiTool {
    /// The MCP server that lists it.
    pub server: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub input: Value,
    pub risk: Risk,
    /// Uses something there is one of (the emulator's trace), so one call at a time though it only reads.
    pub exclusive: bool,
    pub run: Run,
}

impl AiTool {
    pub fn new(
        name: &'static str,
        risk: Risk,
        description: &'static str,
        input: Value,
        run: impl Fn(Value, &mut App, Done) + 'static,
    ) -> Self {
        Self::pictured(name, risk, description, input, move |args, cx, done| {
            let text = |r: Result<String, String>, cx: &mut App| done(r.map(Answer::from), cx);
            run(args, cx, Box::new(text))
        })
    }

    /// A tool that may answer with a picture.
    pub fn pictured(
        name: &'static str,
        risk: Risk,
        description: &'static str,
        input: Value,
        run: impl Fn(Value, &mut App, Answered) + 'static,
    ) -> Self {
        Self {
            server: STUDIO,
            name,
            description,
            input,
            risk,
            exclusive: risk == Risk::Write,
            run: Rc::new(run),
        }
    }

    /// Lists it on a server registered with [`register_server`].
    pub fn on(mut self, server: &'static str) -> Self {
        self.server = server;
        self
    }

    /// One call at a time, though it only reads.
    pub fn exclusive(mut self) -> Self {
        self.exclusive = true;
        self
    }

    /// A tool that answers at once.
    pub fn sync(
        name: &'static str,
        risk: Risk,
        description: &'static str,
        input: Value,
        run: impl Fn(&Value, &mut App) -> Result<String, String> + 'static,
    ) -> Self {
        Self::new(name, risk, description, input, move |args, cx, done| {
            let result = run(&args, cx);
            done(result, cx)
        })
    }

    /// As MCP's `tools/list` describes it.
    pub fn listing(&self) -> Value {
        json!({
            "name": self.name,
            "description": self.description,
            "inputSchema": self.input,
            "annotations": { "readOnlyHint": self.risk == Risk::Read },
        })
    }
}

/// An MCP server a feature adds beside studio, with the tools that are [`AiTool::on`] it.
#[derive(Clone, Copy)]
pub struct AiServer {
    /// Its name in Claude Code: letters, digits and dashes.
    pub id: &'static str,
    /// What MCP Servers says it does.
    pub description: &'static str,
    /// What Claude is told about using its tools.
    pub instructions: &'static str,
    /// Whether the feature is on. While it is not, neither the server nor its tools are there.
    pub enabled: fn(&App) -> bool,
}

#[derive(Default)]
struct Registry {
    servers: Vec<AiServer>,
    tools: Vec<AiTool>,
}
impl Global for Registry {}

/// Adds a server, in the place of one with its id.
pub fn register_server(cx: &mut App, server: AiServer) {
    let list = &mut cx.default_global::<Registry>().servers;
    list.retain(|s| s.id != server.id);
    list.push(server);
}

/// The features' servers that are on.
pub fn servers(cx: &App) -> Vec<AiServer> {
    cx.try_global::<Registry>()
        .map(|r| r.servers.iter().filter(|s| (s.enabled)(cx)).copied())
        .into_iter()
        .flatten()
        .collect()
}

/// Adds a tool, in the place of one with its name.
pub fn register(cx: &mut App, tool: AiTool) {
    let list = &mut cx.default_global::<Registry>().tools;
    list.retain(|t| t.name != tool.name);
    list.push(tool);
}

/// The tools of every server that is on.
pub fn tools(cx: &App) -> Vec<AiTool> {
    let servers = servers(cx);
    cx.try_global::<Registry>()
        .map(|r| r.tools.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t.server == STUDIO || servers.iter().any(|s| s.id == t.server))
        .collect()
}

pub fn find(cx: &App, name: &str) -> Option<AiTool> {
    tools(cx).into_iter().find(|t| t.name == name)
}

// ── What Claude is told with each message ───────────────────────────────────

/// A line or two on what a feature has now (the game, where it is paused, the open file), sent with each message.
pub type ContextFn = fn(&App) -> Option<String>;

#[derive(Default)]
struct Contexts(Vec<ContextFn>);
impl Global for Contexts {}

pub fn register_context(cx: &mut App, f: ContextFn) {
    cx.default_global::<Contexts>().0.push(f);
}

/// Every feature's context, a line each; None when none has any.
pub fn context(cx: &App) -> Option<String> {
    let lines: Vec<String> = cx
        .try_global::<Contexts>()?
        .0
        .iter()
        .filter_map(|f| f(cx))
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

// ── @ mentions in the chat's input ──────────────────────────────────────────

/// Something a feature offers after @ in the chat's input: what the list shows, and what goes in the message.
#[derive(Clone, Debug, PartialEq)]
pub struct Mention {
    pub label: String,
    pub detail: String,
    pub insert: String,
}

/// A feature's mentions for what follows the @ (lower-case; empty for its first few).
pub type MentionFn = fn(&App, &str) -> Vec<Mention>;

#[derive(Default)]
struct Mentions(Vec<MentionFn>);
impl Global for Mentions {}

pub fn register_mentions(cx: &mut App, f: MentionFn) {
    cx.default_global::<Mentions>().0.push(f);
}

pub fn mentions(cx: &App, query: &str) -> Vec<Mention> {
    let q = query.to_lowercase();
    cx.try_global::<Mentions>()
        .map(|m| m.0.iter().flat_map(|f| f(cx, &q)).collect())
        .unwrap_or_default()
}

// ── The game's state, kept before Claude changes it ─────────────────────────

/// What a save answers: the file, or None when there is no game or it cannot.
pub type Saved = Box<dyn FnOnce(Option<std::path::PathBuf>, &mut App)>;
/// Saves the running game's whole state to a file.
pub type SaveGame = fn(&mut App, Saved);
/// Loads a state saved by `SaveGame`.
pub type LoadGame = fn(&mut App, std::path::PathBuf, Done);

struct GameStates {
    save: SaveGame,
    load: LoadGame,
}
impl Global for GameStates {}

/// The console feature's way to save and load the game's state.
pub fn register_game_states(cx: &mut App, save: SaveGame, load: LoadGame) {
    cx.set_global(GameStates { save, load });
}

/// `done` runs after the caller's update ends, also when there is nothing to wait for.
pub fn save_game(cx: &mut App, done: Saved) {
    cx.defer(|cx| match cx.try_global::<GameStates>().map(|g| g.save) {
        Some(save) => save(cx, done),
        None => done(None, cx),
    });
}

/// As `save_game`.
pub fn load_game(cx: &mut App, path: std::path::PathBuf, done: Done) {
    cx.defer(|cx| match cx.try_global::<GameStates>().map(|g| g.load) {
        Some(load) => load(cx, path, done),
        None => done(Err("No emulator can load it.".into()), cx),
    });
}

// ── Schemas and arguments ───────────────────────────────────────────────────

pub fn string(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}
pub fn number(description: &str) -> Value {
    json!({ "type": "number", "description": description })
}
pub fn boolean(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}
pub fn array(description: &str, items: Value) -> Value {
    json!({ "type": "array", "description": description, "items": items })
}
pub fn object(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

/// A string argument, trimmed; None when missing or empty.
pub fn arg(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// A string argument that must be there.
pub fn need(args: &Value, key: &str) -> Result<String, String> {
    arg(args, key).ok_or_else(|| format!("Pass {key}."))
}

pub fn flag(args: &Value, key: &str) -> Option<bool> {
    args.get(key).and_then(Value::as_bool)
}

/// A count argument (a number, or digits in a string), else `default`.
pub fn count(args: &Value, key: &str, default: u64) -> u64 {
    match args.get(key) {
        Some(Value::Number(n)) => n.as_u64().unwrap_or(default),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(default),
        _ => default,
    }
}

/// An address argument: hex, with or without 0x or $ (as Code Designer writes them), or a JSON number.
pub fn address(args: &Value, key: &str) -> Result<u64, String> {
    match args.get(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .ok_or_else(|| format!("{key} is not an address.")),
        Some(Value::String(s)) => {
            parse_hex(s).ok_or_else(|| format!("{key} {s} is not a hex address."))
        }
        _ => Err(format!("Pass {key} (hex).")),
    }
}

pub fn parse_hex(text: &str) -> Option<u64> {
    let t = text.trim().trim_start_matches('$');
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    if t.is_empty() || t.len() > 16 {
        return None;
    }
    u64::from_str_radix(t, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn a_servers_tools_are_there_while_it_is_on(cx: &mut gpui_kit::TestAppContext) {
        struct On(bool);
        impl Global for On {}
        cx.update(|cx| {
            let tool =
                |name| AiTool::sync(name, Risk::Read, "", json!({}), |_, _| Ok(String::new()));
            register(cx, tool("a"));
            register(cx, tool("b").on("maps"));
            register_server(
                cx,
                AiServer {
                    id: "maps",
                    description: "",
                    instructions: "",
                    enabled: |cx| cx.global::<On>().0,
                },
            );
            let names = |cx: &App| tools(cx).iter().map(|t| t.name).collect::<Vec<_>>();
            cx.set_global(On(true));
            assert_eq!((names(cx), servers(cx).len()), (vec!["a", "b"], 1));
            cx.set_global(On(false));
            assert_eq!((names(cx), servers(cx).len()), (vec!["a"], 0));
            assert!(find(cx, "b").is_none());
        });
    }

    #[test]
    fn reads_addresses_as_code_designer_writes_them() {
        let a = json!({ "a": "0x001C8A00", "b": "$2000", "c": "100", "d": 16, "e": "zz" });
        assert_eq!(address(&a, "a"), Ok(0x001C_8A00));
        assert_eq!(address(&a, "b"), Ok(0x2000));
        assert_eq!(address(&a, "c"), Ok(0x100));
        assert_eq!(address(&a, "d"), Ok(16));
        assert!(address(&a, "e").is_err());
        assert!(address(&a, "f").is_err());
        assert_eq!(count(&json!({ "n": "7" }), "n", 1), 7);
        assert_eq!(count(&json!({}), "n", 3), 3);
    }
}
