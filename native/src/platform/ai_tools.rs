//! Tools features give Claude (the old Code Designer bridge's `[CdTool]`s, rebuilt on Studio's own data): each a
//! name, what it does, the JSON schema of its input, whether it only reads or also changes something, and what runs
//! it. The chat's studio MCP server lists them beside its UI tools, so a feature reaches Claude without the chat
//! knowing it. A tool answers once, with text or an error, on the UI thread.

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

/// What a tool answers: the text Claude reads, or why it could not.
pub type Done = Box<dyn FnOnce(Result<String, String>, &mut App)>;
pub type Run = Rc<dyn Fn(Value, &mut App, Done)>;

#[derive(Clone)]
pub struct AiTool {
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
        Self {
            name,
            description,
            input,
            risk,
            exclusive: risk == Risk::Write,
            run: Rc::new(run),
        }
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

#[derive(Default)]
struct Registry(Vec<AiTool>);
impl Global for Registry {}

/// Adds a tool, in the place of one with its name.
pub fn register(cx: &mut App, tool: AiTool) {
    let list = &mut cx.default_global::<Registry>().0;
    list.retain(|t| t.name != tool.name);
    list.push(tool);
}

pub fn tools(cx: &App) -> Vec<AiTool> {
    cx.try_global::<Registry>()
        .map(|r| r.0.clone())
        .unwrap_or_default()
}

pub fn find(cx: &App, name: &str) -> Option<AiTool> {
    cx.try_global::<Registry>()?
        .0
        .iter()
        .find(|t| t.name == name)
        .cloned()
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
