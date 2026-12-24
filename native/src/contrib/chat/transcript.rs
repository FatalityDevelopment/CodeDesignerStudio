//! A chat's transcript, built from Claude Code's stream-json output (`server/src/chat/transcript.ts`): each line the
//! CLI prints becomes changes to a list of chat items (the user's messages, Claude's text streamed as it is
//! written, thinking, tool calls with their results, approval requests, hooks and the end-of-turn summary). Items
//! have ids, so changes are upserts. Items are saved as the web build saves them, so a chat moves between the two.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

/// Tool results are cut to this length for the view (the CLI keeps the whole thing).
pub const MAX_RESULT_CHARS: usize = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolStatus {
    Running,
    Done,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Pending,
    Allowed,
    Denied,
}

/// What a turn read and kept, beyond its input and output totals (`server/src/chat/transcript.ts`): input split into
/// uncached, cache reads and cache writes; the context after the turn and the model's context window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TurnTokens {
    pub uncached: Option<u64>,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    pub context: Option<u64>,
    pub context_window: Option<u64>,
}

/// A tool result's size in tokens, estimated as the web build does (a token per 4 characters).
pub fn estimate_tokens(text: &str) -> u64 {
    text.len().div_ceil(4) as u64
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChatItem {
    User {
        id: String,
        text: String,
        queued: bool,
    },
    Text {
        id: String,
        text: String,
        parent: Option<String>,
    },
    Thinking {
        id: String,
        text: String,
        parent: Option<String>,
    },
    Tool {
        id: String,
        name: String,
        input: Value,
        status: ToolStatus,
        result: Option<String>,
        parent: Option<String>,
        /// The result's size (estimated), for Token Usage.
        result_tokens: Option<u64>,
    },
    Permission {
        id: String,
        tool_name: String,
        input: Value,
        status: Answer,
    },
    Result {
        id: String,
        is_error: bool,
        text: Option<String>,
        cost_usd: Option<f64>,
        duration_ms: Option<u64>,
        input_tokens: Option<u64>,
        output_tokens: Option<u64>,
        tokens: TurnTokens,
    },
    Hook {
        id: String,
        event: String,
        name: String,
        status: ToolStatus,
        output: Option<String>,
    },
    Notice {
        id: String,
        error: bool,
        text: String,
    },
    /// A kind this build does not show (the web build's changed-files cards): kept so saving loses nothing.
    Other { id: String, value: Value },
}

impl ChatItem {
    pub fn id(&self) -> &str {
        match self {
            ChatItem::User { id, .. }
            | ChatItem::Text { id, .. }
            | ChatItem::Thinking { id, .. }
            | ChatItem::Tool { id, .. }
            | ChatItem::Permission { id, .. }
            | ChatItem::Result { id, .. }
            | ChatItem::Hook { id, .. }
            | ChatItem::Notice { id, .. }
            | ChatItem::Other { id, .. } => id,
        }
    }

    /// As the web build saves it.
    pub fn to_json(&self) -> Value {
        let status = |s: &ToolStatus| match s {
            ToolStatus::Running => "running",
            ToolStatus::Done => "done",
            ToolStatus::Error => "error",
        };
        match self {
            ChatItem::User { id, text, queued } => {
                let mut v = json!({ "kind": "user", "id": id, "text": text });
                if *queued {
                    v["queued"] = true.into();
                }
                v
            }
            ChatItem::Text { id, text, parent } => {
                json!({ "kind": "text", "id": id, "text": text, "parent": parent })
            }
            ChatItem::Thinking { id, text, parent } => {
                json!({ "kind": "thinking", "id": id, "text": text, "parent": parent })
            }
            ChatItem::Tool {
                id,
                name,
                input,
                status: s,
                result,
                parent,
                result_tokens,
            } => {
                let mut v = json!({ "kind": "tool", "id": id, "name": name, "input": input, "status": status(s), "parent": parent });
                if let Some(r) = result {
                    v["result"] = r.clone().into();
                }
                if let Some(n) = result_tokens {
                    v["resultTokens"] = (*n).into();
                }
                v
            }
            ChatItem::Permission {
                id,
                tool_name,
                input,
                status,
            } => json!({
                "kind": "permission", "id": id, "toolName": tool_name, "input": input,
                "status": match status { Answer::Pending => "pending", Answer::Allowed => "allowed", Answer::Denied => "denied" },
            }),
            ChatItem::Result {
                id,
                is_error,
                text,
                cost_usd,
                duration_ms,
                input_tokens,
                output_tokens,
                tokens: t,
            } => json!({
                "kind": "result", "id": id, "isError": is_error, "text": text, "costUsd": cost_usd,
                "durationMs": duration_ms, "inputTokens": input_tokens, "outputTokens": output_tokens,
                "uncachedTokens": t.uncached, "cacheReadTokens": t.cache_read, "cacheWriteTokens": t.cache_write,
                "contextTokens": t.context, "contextWindow": t.context_window,
            }),
            ChatItem::Hook {
                id,
                event,
                name,
                status: s,
                output,
            } => {
                json!({ "kind": "hook", "id": id, "event": event, "name": name, "status": status(s), "output": output })
            }
            ChatItem::Notice { id, error, text } => {
                json!({ "kind": "notice", "id": id, "level": if *error { "error" } else { "info" }, "text": text })
            }
            ChatItem::Other { value, .. } => value.clone(),
        }
    }

    /// From what the web build (or this one) saved.
    pub fn from_json(v: &Value) -> Option<ChatItem> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let id = s("id")?;
        let parent = s("parent");
        let tool_status = || match v.get("status").and_then(Value::as_str) {
            Some("done") => ToolStatus::Done,
            Some("error") => ToolStatus::Error,
            _ => ToolStatus::Running,
        };
        Some(match v.get("kind").and_then(Value::as_str)? {
            "user" => ChatItem::User {
                id,
                text: s("text")?,
                queued: false,
            },
            "text" => ChatItem::Text {
                id,
                text: s("text")?,
                parent,
            },
            "thinking" => ChatItem::Thinking {
                id,
                text: s("text")?,
                parent,
            },
            "tool" => ChatItem::Tool {
                id,
                name: s("name")?,
                input: v.get("input").cloned().unwrap_or(Value::Null),
                status: tool_status(),
                result: s("result"),
                parent,
                result_tokens: v.get("resultTokens").and_then(Value::as_u64),
            },
            "permission" => ChatItem::Permission {
                id,
                tool_name: s("toolName")?,
                input: v.get("input").cloned().unwrap_or(Value::Null),
                status: match v.get("status").and_then(Value::as_str) {
                    Some("allowed") => Answer::Allowed,
                    // A request left pending when the chat was saved can no longer be answered.
                    _ => Answer::Denied,
                },
            },
            "result" => ChatItem::Result {
                id,
                is_error: v.get("isError").and_then(Value::as_bool).unwrap_or(false),
                text: s("text"),
                cost_usd: v.get("costUsd").and_then(Value::as_f64),
                duration_ms: v.get("durationMs").and_then(Value::as_u64),
                input_tokens: v.get("inputTokens").and_then(Value::as_u64),
                output_tokens: v.get("outputTokens").and_then(Value::as_u64),
                tokens: TurnTokens {
                    uncached: v.get("uncachedTokens").and_then(Value::as_u64),
                    cache_read: v.get("cacheReadTokens").and_then(Value::as_u64),
                    cache_write: v.get("cacheWriteTokens").and_then(Value::as_u64),
                    context: v.get("contextTokens").and_then(Value::as_u64),
                    context_window: v.get("contextWindow").and_then(Value::as_u64),
                },
            },
            "hook" => ChatItem::Hook {
                id,
                event: s("event")?,
                name: s("name")?,
                status: tool_status(),
                output: s("output"),
            },
            "notice" => ChatItem::Notice {
                id,
                error: s("level").as_deref() == Some("error"),
                text: s("text")?,
            },
            _ => ChatItem::Other {
                id,
                value: v.clone(),
            },
        })
    }
}

fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|c| match c.get("type").and_then(Value::as_str) {
                Some("text") => c.get("text").and_then(Value::as_str).map(str::to_owned),
                Some("image") => Some("[image]".into()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn clip(text: &str) -> String {
    if text.chars().count() <= MAX_RESULT_CHARS {
        return text.to_owned();
    }
    let cut: String = text.chars().take(MAX_RESULT_CHARS).collect();
    format!(
        "{cut}\n… ({} more characters)",
        text.chars().count() - MAX_RESULT_CHARS
    )
}

fn tokens(usage: Option<&Value>, keys: &[&str]) -> Option<u64> {
    let u = usage?;
    let values: Vec<u64> = keys
        .iter()
        .filter_map(|k| u.get(*k).and_then(Value::as_u64))
        .collect();
    (!values.is_empty()).then(|| values.iter().sum())
}

#[derive(Default)]
pub struct Transcript {
    pub items: Vec<ChatItem>,
    at: HashMap<String, usize>,
    /// Claude Code's session id (from its init message), for --resume.
    pub session_id: Option<String>,
    pub model: Option<String>,
    /// The MCP servers Claude Code connected to: name and status.
    pub mcp_servers: Vec<(String, String)>,
    current_message: HashMap<Option<String>, String>,
    streamed: HashSet<String>,
    /// The context after the latest main-thread message (its input, cache and output), for the turn's result.
    context_tokens: Option<u64>,
    counter: u64,
    /// Pictures by item: the user's attachments and the images tool results returned, as files (see `images`).
    pub images: HashMap<String, Vec<String>>,
}

impl Transcript {
    pub fn new(items: Vec<ChatItem>) -> Self {
        let mut t = Self::default();
        for item in items {
            t.upsert(item);
        }
        t
    }

    pub fn get(&self, id: &str) -> Option<&ChatItem> {
        self.at.get(id).map(|i| &self.items[*i])
    }

    pub fn upsert(&mut self, item: ChatItem) {
        match self.at.get(item.id()) {
            Some(i) => self.items[*i] = item,
            None => {
                self.at.insert(item.id().to_owned(), self.items.len());
                self.items.push(item);
            }
        }
    }

    /// Puts an item in right after another (at the end when that one is gone), or in its place when it is there.
    pub fn put_after(&mut self, id: &str, item: ChatItem) {
        let after = self.at.get(id).map(|i| i + 1);
        match after.filter(|_| !self.at.contains_key(item.id())) {
            Some(i) => {
                self.items.insert(i, item);
                for (i, item) in self.items.iter().enumerate().skip(i) {
                    self.at.insert(item.id().to_owned(), i);
                }
            }
            None => self.upsert(item),
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.items.retain(|i| i.id() != id);
        self.at = self
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| (item.id().to_owned(), i))
            .collect();
    }

    pub fn next_id(&mut self, prefix: &str) -> String {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        self.counter += 1;
        format!("{prefix}-{now:x}-{:x}", self.counter)
    }

    /// Adds what came next of a text or a thinking block, where it is; false when there is none yet.
    fn add_to(&mut self, id: &str, more: &str) -> bool {
        match self.at.get(id).map(|i| &mut self.items[*i]) {
            Some(ChatItem::Text { text, .. } | ChatItem::Thinking { text, .. }) => {
                text.push_str(more);
                true
            }
            _ => false,
        }
    }

    /// Ends what a turn left open, when it or Claude Code ended: a tool still running was interrupted, and a request
    /// left unanswered is moot.
    pub fn settle(&mut self) {
        let stale: Vec<ChatItem> = self
            .items
            .iter()
            .filter(|item| {
                matches!(
                    item,
                    ChatItem::Tool {
                        status: ToolStatus::Running,
                        ..
                    } | ChatItem::Permission {
                        status: Answer::Pending,
                        ..
                    }
                )
            })
            .cloned()
            .collect();
        for mut item in stale {
            match &mut item {
                ChatItem::Tool { status, result, .. } => {
                    *status = ToolStatus::Error;
                    result.get_or_insert_with(|| "Stopped.".into());
                }
                ChatItem::Permission { status, .. } => *status = Answer::Denied,
                _ => {}
            }
            self.upsert(item);
        }
    }

    /// Claude Code no longer waits for this request's answer: its card takes none.
    pub fn withdraw(&mut self, request_id: &str) {
        if let Some(ChatItem::Permission {
            status: Answer::Pending,
            ..
        }) = self.get(request_id)
            && let Some(mut item) = self.get(request_id).cloned()
        {
            if let ChatItem::Permission { status, .. } = &mut item {
                *status = Answer::Denied;
            }
            self.upsert(item);
        }
    }

    /// One line of CLI output. Control requests are the session's business.
    pub fn ingest(&mut self, line: &Value) {
        let parent = line
            .get("parent_tool_use_id")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        match line.get("type").and_then(Value::as_str) {
            Some("system") => match line.get("subtype").and_then(Value::as_str) {
                Some("init") => {
                    self.session_id = s(line, "session_id").or(self.session_id.take());
                    self.model = s(line, "model").or(self.model.take());
                    if let Some(servers) = line.get("mcp_servers").and_then(Value::as_array) {
                        self.mcp_servers = servers
                            .iter()
                            .filter_map(|x| {
                                Some((
                                    s(x, "name")?,
                                    s(x, "status").unwrap_or_else(|| "unknown".into()),
                                ))
                            })
                            .collect();
                    }
                }
                Some("api_retry") => {
                    let id = self.next_id("retry");
                    let attempt = line
                        .get("attempt")
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "?".into());
                    self.upsert(ChatItem::Notice {
                        id,
                        error: false,
                        text: format!("The API is busy; retrying (attempt {attempt})."),
                    });
                }
                Some(sub) if sub.starts_with("hook_") => self.hook(line, sub),
                _ => {}
            },
            Some("stream_event") => {
                let Some(e) = line.get("event") else { return };
                match e.get("type").and_then(Value::as_str) {
                    Some("message_start") => {
                        if let Some(id) = e.get("message").and_then(|m| s(m, "id")) {
                            self.current_message.insert(parent.clone(), id.clone());
                            self.streamed.insert(id);
                        }
                    }
                    Some("content_block_start" | "content_block_delta") => {
                        let Some(msg) = self.current_message.get(&parent).cloned() else {
                            return;
                        };
                        let key = format!(
                            "{msg}:{}",
                            e.get("index").and_then(Value::as_u64).unwrap_or(0)
                        );
                        let block = e.get("content_block");
                        let delta = e.get("delta");
                        match (
                            block.and_then(|b| s(b, "type")).as_deref(),
                            delta.and_then(|d| s(d, "type")).as_deref(),
                        ) {
                            (Some("text"), _) => {
                                let text = block.and_then(|b| s(b, "text")).unwrap_or_default();
                                self.upsert(ChatItem::Text {
                                    id: key,
                                    text,
                                    parent,
                                });
                            }
                            (Some("thinking"), _) => {
                                let text = block.and_then(|b| s(b, "thinking")).unwrap_or_default();
                                self.upsert(ChatItem::Thinking {
                                    id: key,
                                    text,
                                    parent,
                                });
                            }
                            (Some("tool_use"), _) => {
                                let b = block.unwrap();
                                self.upsert(ChatItem::Tool {
                                    id: s(b, "id").unwrap_or(key),
                                    name: s(b, "name").unwrap_or_default(),
                                    input: json!({}),
                                    status: ToolStatus::Running,
                                    result: None,
                                    parent,
                                    result_tokens: None,
                                });
                            }
                            (_, Some("text_delta")) => {
                                let text = delta.and_then(|d| s(d, "text")).unwrap_or_default();
                                if !self.add_to(&key, &text) {
                                    self.upsert(ChatItem::Text {
                                        id: key,
                                        text,
                                        parent,
                                    });
                                }
                            }
                            (_, Some("thinking_delta")) => {
                                let text = delta.and_then(|d| s(d, "thinking")).unwrap_or_default();
                                if !self.add_to(&key, &text) {
                                    self.upsert(ChatItem::Thinking {
                                        id: key,
                                        text,
                                        parent,
                                    });
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            Some("assistant") => {
                let Some(message) = line.get("message") else {
                    return;
                };
                let message_id = s(message, "id");
                let was_streamed = message_id
                    .as_ref()
                    .is_some_and(|id| self.streamed.contains(id));
                if parent.is_none() && s(message, "model").as_deref() != Some("<synthetic>") {
                    let size = tokens(
                        message.get("usage"),
                        &[
                            "input_tokens",
                            "cache_read_input_tokens",
                            "cache_creation_input_tokens",
                            "output_tokens",
                        ],
                    );
                    if let Some(size) = size.filter(|n| *n > 0) {
                        self.context_tokens = Some(size);
                    }
                }
                let blocks = message
                    .get("content")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for (i, block) in blocks.iter().enumerate() {
                    match block.get("type").and_then(Value::as_str) {
                        Some("tool_use") => {
                            let Some(id) = s(block, "id") else { continue };
                            let (status, result, result_tokens) = match self.get(&id) {
                                Some(ChatItem::Tool {
                                    status,
                                    result,
                                    result_tokens,
                                    ..
                                }) => (*status, result.clone(), *result_tokens),
                                _ => (ToolStatus::Running, None, None),
                            };
                            self.upsert(ChatItem::Tool {
                                id,
                                name: s(block, "name").unwrap_or_default(),
                                input: block.get("input").cloned().unwrap_or(json!({})),
                                status,
                                result,
                                parent: parent.clone(),
                                result_tokens,
                            });
                        }
                        Some("text") if !was_streamed => {
                            let Some(text) = s(block, "text").filter(|t| !t.is_empty()) else {
                                continue;
                            };
                            // Without partial messages (or a subagent's forwarded text), the whole text arrives here.
                            let id = format!(
                                "{}:t{i}",
                                message_id.clone().unwrap_or_else(|| self.next_id("msg"))
                            );
                            self.upsert(ChatItem::Text {
                                id,
                                text,
                                parent: parent.clone(),
                            });
                        }
                        _ => {}
                    }
                }
            }
            Some("user") => {
                let blocks = line
                    .get("message")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for block in blocks
                    .iter()
                    .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_result"))
                {
                    let Some(tool_id) = s(block, "tool_use_id") else {
                        continue;
                    };
                    let Some(ChatItem::Tool {
                        id,
                        name,
                        input,
                        parent,
                        ..
                    }) = self.get(&tool_id).cloned()
                    else {
                        continue;
                    };
                    let error = block
                        .get("is_error")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let content = block.get("content").unwrap_or(&Value::Null);
                    let text = result_text(content);
                    let mut pictures: Vec<String> = Vec::new();
                    for picture in content
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|b| b.get("type").and_then(Value::as_str) == Some("image"))
                        .filter_map(super::images::store_block)
                        .map(|p| p.to_string_lossy().into_owned())
                    {
                        // Kept by content: one given twice is shown once.
                        if !pictures.contains(&picture) {
                            pictures.push(picture);
                        }
                    }
                    if !pictures.is_empty() {
                        self.images.insert(id.clone(), pictures);
                    }
                    self.upsert(ChatItem::Tool {
                        id,
                        name,
                        input,
                        status: if error {
                            ToolStatus::Error
                        } else {
                            ToolStatus::Done
                        },
                        result: Some(clip(&text)),
                        parent,
                        result_tokens: Some(estimate_tokens(&text)),
                    });
                }
            }
            Some("result") => {
                self.session_id = s(line, "session_id").or(self.session_id.take());
                self.settle();
                let is_error = line
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let usage = line.get("usage");
                let id = self.next_id("result");
                self.upsert(ChatItem::Result {
                    id,
                    is_error,
                    // A failed turn says why in `errors` (error_during_execution, error_max_turns): shown with it.
                    text: is_error.then(|| {
                        let errors: Vec<&str> = line
                            .get("errors")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::trim)
                            .filter(|e| !e.is_empty())
                            .collect();
                        s(line, "result")
                            .or_else(|| {
                                (!errors.is_empty()).then(|| match s(line, "subtype") {
                                    Some(kind) => format!("{kind}: {}", errors.join("\n")),
                                    None => errors.join("\n"),
                                })
                            })
                            .or_else(|| s(line, "subtype"))
                            .unwrap_or_default()
                    }),
                    cost_usd: line.get("total_cost_usd").and_then(Value::as_f64),
                    duration_ms: line.get("duration_ms").and_then(Value::as_u64),
                    input_tokens: tokens(
                        usage,
                        &[
                            "input_tokens",
                            "cache_read_input_tokens",
                            "cache_creation_input_tokens",
                        ],
                    ),
                    output_tokens: tokens(usage, &["output_tokens"]),
                    tokens: TurnTokens {
                        uncached: tokens(usage, &["input_tokens"]),
                        cache_read: tokens(usage, &["cache_read_input_tokens"]),
                        cache_write: tokens(usage, &["cache_creation_input_tokens"]),
                        context: self.context_tokens,
                        context_window: line.get("modelUsage").and_then(Value::as_object).and_then(
                            |m| {
                                m.values()
                                    .filter_map(|u| u.get("contextWindow").and_then(Value::as_u64))
                                    .max()
                            },
                        ),
                    },
                });
            }
            _ => {}
        }
    }

    /// A hook's lifecycle event (--include-hook-events): the user's hooks, while running and with what they printed.
    fn hook(&mut self, line: &Value, subtype: &str) {
        let s = |k: &str| line.get(k).and_then(Value::as_str).map(str::to_owned);
        let name = s("hook_name")
            .or_else(|| s("command"))
            .or_else(|| s("name"))
            .unwrap_or_default();
        if name.to_lowercase().contains("callback")
            || name.contains("cds-")
            || s("hook_type").as_deref() == Some("callback")
        {
            return;
        }
        let event = s("hook_event")
            .or_else(|| s("hook_event_name"))
            .or_else(|| s("event"))
            .unwrap_or_else(|| "hook".into());
        let id = format!(
            "hook:{}",
            s("hook_id").unwrap_or_else(|| format!("{event}:{name}"))
        );
        let output = match s("output") {
            Some(o) => Some(o),
            None => {
                let printed: Vec<String> = [s("stdout"), s("stderr")]
                    .into_iter()
                    .flatten()
                    .filter(|t| !t.trim().is_empty())
                    .collect();
                (!printed.is_empty()).then(|| printed.join("\n"))
            }
        }
        .filter(|o| !o.trim().is_empty())
        .or_else(|| match self.get(&id) {
            Some(ChatItem::Hook { output, .. }) => output.clone(),
            _ => None,
        });
        let failed = line
            .get("exit_code")
            .and_then(Value::as_i64)
            .is_some_and(|c| c != 0)
            || matches!(s("outcome").as_deref(), Some("error" | "blocked"));
        let status = if subtype == "hook_response" {
            if failed {
                ToolStatus::Error
            } else {
                ToolStatus::Done
            }
        } else {
            ToolStatus::Running
        };
        let shown = name
            .strip_prefix(&format!("{event}:"))
            .unwrap_or(&name)
            .to_owned();
        self.upsert(ChatItem::Hook {
            id,
            name: if shown.is_empty() {
                event.clone()
            } else {
                shown
            },
            event,
            status,
            output: output.map(|o| clip(&o)),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(t: &mut Transcript, lines: &[Value]) {
        for l in lines {
            t.ingest(l);
        }
    }

    #[test]
    fn streams_text_and_tool_calls_into_items() {
        let mut t = Transcript::default();
        feed(
            &mut t,
            &[
                json!({"type":"system","subtype":"init","session_id":"s1","model":"claude-opus-5-5","mcp_servers":[{"name":"studio","status":"connected"}]}),
                json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"m1"}}}),
                json!({"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}}),
                json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hel"}}}),
                json!({"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"lo"}}}),
                json!({"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"Hello"},{"type":"tool_use","id":"tu1","name":"Bash","input":{"command":"ls"}}]}}),
                json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu1","content":[{"type":"text","text":"a.txt"}]}]}}),
                json!({"type":"result","session_id":"s1","total_cost_usd":0.01,"duration_ms":1200,"usage":{"input_tokens":10,"cache_read_input_tokens":5,"output_tokens":7}}),
            ],
        );
        assert_eq!(t.session_id.as_deref(), Some("s1"));
        assert_eq!(t.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(
            t.mcp_servers,
            [("studio".to_owned(), "connected".to_owned())]
        );
        assert_eq!(
            t.items.len(),
            3,
            "the streamed text once, the tool, the result"
        );
        assert!(matches!(&t.items[0], ChatItem::Text { text, .. } if text == "Hello"));
        assert!(
            matches!(&t.items[1], ChatItem::Tool { status: ToolStatus::Done, result: Some(r), .. } if r == "a.txt")
        );
        assert!(matches!(
            &t.items[2],
            ChatItem::Result {
                input_tokens: Some(15),
                output_tokens: Some(7),
                ..
            }
        ));
    }

    #[test]
    fn a_failed_turn_shows_why() {
        let mut t = Transcript::default();
        feed(
            &mut t,
            &[
                json!({"type":"result","is_error":true,"subtype":"error_during_execution","errors":["MCP server \"xbox\" failed"]}),
            ],
        );
        assert!(
            matches!(&t.items[0], ChatItem::Result { text: Some(x), .. } if x == "error_during_execution: MCP server \"xbox\" failed")
        );
    }

    #[test]
    fn ends_a_turn_with_running_tools_stopped_and_saves_as_the_web_build() {
        let mut t = Transcript::default();
        feed(
            &mut t,
            &[
                json!({"type":"assistant","message":{"id":"m1","content":[{"type":"tool_use","id":"tu1","name":"Read","input":{"file_path":"C:/a.txt"}}]}}),
                json!({"type":"result","is_error":true,"subtype":"error_during_execution"}),
            ],
        );
        assert!(
            matches!(&t.items[0], ChatItem::Tool { status: ToolStatus::Error, result: Some(r), .. } if r == "Stopped.")
        );
        assert!(
            matches!(&t.items[1], ChatItem::Result { is_error: true, text: Some(x), .. } if x == "error_during_execution")
        );
        for item in &t.items {
            assert_eq!(ChatItem::from_json(&item.to_json()).as_ref(), Some(item));
        }
        let edits = json!({"kind":"edits","id":"edits:u1","turn":0,"files":[]});
        assert_eq!(
            ChatItem::from_json(&edits).map(|i| i.to_json()),
            Some(edits),
            "kept as it was"
        );
    }

    #[test]
    fn requests_nobody_waits_for_take_no_answer() {
        let mut t = Transcript::default();
        let ask = |id: &str| ChatItem::Permission {
            id: id.into(),
            tool_name: "Bash".into(),
            input: json!({}),
            status: Answer::Pending,
        };
        let status = |t: &Transcript, id: &str| match t.get(id) {
            Some(ChatItem::Permission { status, .. }) => *status,
            _ => panic!("no card"),
        };
        t.upsert(ask("r1"));
        t.upsert(ask("r2"));
        t.withdraw("r1");
        t.withdraw("unknown");
        assert!(status(&t, "r1") == Answer::Denied && status(&t, "r2") == Answer::Pending);
        // Claude Code ended.
        t.settle();
        assert!(status(&t, "r2") == Answer::Denied);
    }

    #[test]
    fn puts_a_card_under_its_call() {
        let card = |id: &str| ChatItem::Other {
            id: id.into(),
            value: json!({}),
        };
        let mut t = Transcript::default();
        t.upsert(card("a"));
        t.upsert(card("b"));
        t.put_after("a", card("p"));
        t.put_after("b", card("p"));
        t.put_after("gone", card("q"));
        let ids: Vec<_> = t.items.iter().map(|i| i.id()).collect();
        assert_eq!(ids, ["a", "p", "b", "q"]);
        assert_eq!(t.get("b").unwrap().id(), "b");
    }
}
