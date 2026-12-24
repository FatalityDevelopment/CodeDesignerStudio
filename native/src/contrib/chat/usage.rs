//! Token Usage (`web/src/contrib/chat/usage.ts`, `usageEditor.tsx`): where a chat's tokens go. What fills the
//! context window (system prompt, built-in tools, each MCP server's tools loaded or deferred, memory files, skills,
//! the conversation), what each turn read and wrote, which tools' results were largest, the session's cost per
//! model and the plan's rate limits. The context meter shows in the chat's header and the status bar.

use std::{collections::HashMap, time::Duration};

use gpui_kit::{
    AnyElement, App, AppContext, Context, FocusHandle, Focusable, Global, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder, px, relative, rgb,
};
use serde_json::Value;

use super::{
    Chat,
    accounts::{button, card, muted, page},
    engine::Engine,
    transcript::ChatItem,
};
use crate::{
    base::icons::{self, Glyph, icon},
    platform::{commands, configuration},
    theme,
};

pub const USAGE: &str = "chat.usage";

// ── What Claude Code reports (server/src/chat/usage.ts) ─────────────────────

#[derive(Clone, Default)]
pub struct McpServer {
    pub name: String,
    pub tokens: u64,
    pub loaded_tokens: u64,
    /// Name, tokens, loaded.
    pub tools: Vec<(String, u64, bool)>,
}

#[derive(Clone, Default)]
pub struct Messages {
    pub tool_calls: u64,
    pub tool_results: u64,
    pub assistant: u64,
    pub user: u64,
    pub attachments: u64,
}

#[derive(Clone, Default)]
pub struct ContextUsage {
    pub model: Option<String>,
    pub total: u64,
    pub max: u64,
    pub percentage: f64,
    pub auto_compact: Option<u64>,
    /// Name, tokens, kind ("deferred", "free" or used).
    pub categories: Vec<(String, u64, String)>,
    pub mcp_servers: Vec<McpServer>,
    pub memory_files: Vec<(String, u64)>,
    pub skills: Vec<(String, u64)>,
    pub messages: Option<Messages>,
}

#[derive(Clone)]
pub struct RateLimit {
    pub label: String,
    pub percent: f64,
    pub resets_at: Option<String>,
    pub severity: String,
}

#[derive(Clone)]
pub struct ModelUsage {
    pub model: String,
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub cost: f64,
}

#[derive(Clone, Default)]
pub struct SessionUsage {
    pub cost: f64,
    pub lines_added: u64,
    pub lines_removed: u64,
    pub models: Vec<ModelUsage>,
    pub subscription: Option<String>,
    pub rate_limits: Vec<RateLimit>,
}

fn num(v: &Value, k: &str) -> u64 {
    v.get(k)
        .and_then(Value::as_f64)
        .map(|n| n.max(0.) as u64)
        .unwrap_or(0)
}

fn float(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.)
}

fn text(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn list(v: Option<&Value>) -> impl Iterator<Item = &Value> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|x| x.is_object())
}

pub fn parse_context(a: &Value) -> ContextUsage {
    let mut servers: Vec<McpServer> = Vec::new();
    for t in list(a.get("mcpTools")) {
        let name = Some(text(t, "serverName"))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "unknown".into());
        let at = match servers.iter().position(|s| s.name == name) {
            Some(i) => i,
            None => {
                servers.push(McpServer {
                    name: name.clone(),
                    ..Default::default()
                });
                servers.len() - 1
            }
        };
        let s = &mut servers[at];
        let loaded = t.get("isLoaded").and_then(Value::as_bool) != Some(false);
        let tokens = num(t, "tokens");
        let tool = text(t, "name");
        let prefix = format!("mcp__{name}__");
        let tool = tool
            .strip_prefix(&prefix)
            .map(str::to_owned)
            .unwrap_or(tool);
        s.tools.push((tool, tokens, loaded));
        s.tokens += tokens;
        if loaded {
            s.loaded_tokens += tokens;
        }
    }
    for s in &mut servers {
        s.tools.sort_by_key(|t| std::cmp::Reverse(t.1));
    }
    servers.sort_by_key(|s| std::cmp::Reverse(s.tokens));
    let mut skills: Vec<(String, u64)> =
        list(a.get("skills").and_then(|s| s.get("skillFrontmatter")))
            .map(|s| (text(s, "name"), num(s, "tokens")))
            .collect();
    skills.sort_by_key(|s| std::cmp::Reverse(s.1));
    ContextUsage {
        model: Some(text(a, "model")).filter(|m| !m.is_empty()),
        total: num(a, "totalTokens"),
        max: num(a, "maxTokens"),
        percentage: float(a, "percentage"),
        auto_compact: (a.get("isAutoCompactEnabled").and_then(Value::as_bool) != Some(false))
            .then(|| num(a, "autoCompactThreshold"))
            .filter(|n| *n > 0),
        categories: list(a.get("categories"))
            .map(|c| {
                let kind = Some(text(c, "kind"))
                    .filter(|k| !k.is_empty())
                    .unwrap_or_else(|| {
                        if c.get("isDeferred").and_then(Value::as_bool) == Some(true) {
                            "deferred".into()
                        } else {
                            "used".into()
                        }
                    });
                (text(c, "name"), num(c, "tokens"), kind)
            })
            .collect(),
        mcp_servers: servers,
        memory_files: list(a.get("memoryFiles"))
            .map(|f| (text(f, "path"), num(f, "tokens")))
            .collect(),
        skills,
        messages: a
            .get("messageBreakdown")
            .filter(|m| m.is_object())
            .map(|m| Messages {
                tool_calls: num(m, "toolCallTokens"),
                tool_results: num(m, "toolResultTokens"),
                assistant: num(m, "assistantMessageTokens"),
                user: num(m, "userMessageTokens"),
                attachments: num(m, "attachmentTokens"),
            }),
    }
}

fn rate_limits(r: Option<&Value>) -> Vec<RateLimit> {
    let Some(o) = r.filter(|r| r.is_object()) else {
        return Vec::new();
    };
    if o.get("limits").is_some_and(Value::is_array) {
        return list(o.get("limits"))
            .map(|l| {
                let scope = |k: &str| {
                    l.get("scope")
                        .and_then(|s| s.get(k))
                        .map(|m| text(m, "display_name"))
                        .filter(|n| !n.is_empty())
                };
                RateLimit {
                    label: scope("model")
                        .or_else(|| scope("surface"))
                        .unwrap_or_else(|| text(l, "kind").replace('_', " ")),
                    percent: float(l, "percent"),
                    resets_at: Some(text(l, "resets_at")).filter(|r| !r.is_empty()),
                    severity: Some(text(l, "severity"))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "normal".into()),
                }
            })
            .collect();
    }
    o.as_object()
        .into_iter()
        .flatten()
        .filter(|(_, v)| v.get("utilization").is_some())
        .map(|(k, v)| {
            let percent = float(v, "utilization");
            RateLimit {
                label: k.replace('_', " "),
                percent,
                resets_at: Some(text(v, "resets_at")).filter(|r| !r.is_empty()),
                severity: fill_level_of(percent / 100.).into(),
            }
        })
        .collect()
}

pub fn parse_usage(a: &Value) -> SessionUsage {
    let s = a.get("session").cloned().unwrap_or(Value::Null);
    let models = s
        .get("model_usage")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(model, u)| ModelUsage {
            model: model.clone(),
            input: num(u, "inputTokens"),
            cache_read: num(u, "cacheReadInputTokens"),
            cache_write: num(u, "cacheCreationInputTokens"),
            output: num(u, "outputTokens"),
            cost: float(u, "costUSD"),
        })
        .collect();
    SessionUsage {
        cost: float(&s, "total_cost_usd"),
        lines_added: num(&s, "total_lines_added"),
        lines_removed: num(&s, "total_lines_removed"),
        models,
        subscription: Some(text(a, "subscription_type")).filter(|t| !t.is_empty()),
        rate_limits: rate_limits(a.get("rate_limits")),
    }
}

// ── The chat's own numbers (from its items) ─────────────────────────────────

/// 1234 → 1.2k, 1234567 → 1.23M.
pub fn format_tokens(n: u64) -> String {
    let trim = |s: String| {
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s
        }
    };
    if n >= 1_000_000 {
        let digits = if n >= 10_000_000 { 1 } else { 2 };
        format!("{}M", trim(format!("{:.*}", digits, n as f64 / 1e6)))
    } else if n >= 1000 {
        let digits = if n >= 10_000 { 0 } else { 1 };
        format!("{}k", trim(format!("{:.*}", digits, n as f64 / 1e3)))
    } else {
        n.to_string()
    }
}

pub struct Turn {
    pub duration_ms: Option<u64>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub context: Option<u64>,
    pub cost: Option<f64>,
}

pub struct ToolTotal {
    pub name: String,
    pub server: Option<String>,
    pub calls: u64,
    pub tokens: u64,
    pub largest: u64,
}

#[derive(Default)]
pub struct Totals {
    pub turns: Vec<Turn>,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    /// The context after the latest turn, and how much it holds (when Claude Code said).
    pub context: Option<u64>,
    pub context_window: Option<u64>,
    /// Tool results' tokens by tool (MCP tools as server and tool), biggest first.
    pub tools: Vec<ToolTotal>,
}

/// What the context meter needs of the totals: it is drawn with every key typed.
struct Fill {
    turns: usize,
    context: Option<u64>,
    context_window: Option<u64>,
}

fn fill(items: &[ChatItem]) -> Fill {
    let mut fill = Fill {
        turns: 0,
        context: None,
        context_window: None,
    };
    for item in items {
        if let ChatItem::Result {
            is_error: false,
            input_tokens: Some(_),
            tokens,
            ..
        } = item
        {
            fill.turns += 1;
            fill.context = tokens.context.or(fill.context);
            fill.context_window = tokens.context_window.or(fill.context_window);
        }
    }
    fill
}

pub fn totals(items: &[ChatItem]) -> Totals {
    let mut t = Totals::default();
    let mut tools: HashMap<String, ToolTotal> = HashMap::new();
    for item in items {
        match item {
            ChatItem::Result {
                is_error: false,
                input_tokens: Some(input),
                output_tokens,
                duration_ms,
                cost_usd,
                tokens,
                ..
            } => {
                let turn = Turn {
                    duration_ms: *duration_ms,
                    input: *input,
                    output: output_tokens.unwrap_or(0),
                    cache_read: tokens.cache_read.unwrap_or(0),
                    cache_write: tokens.cache_write.unwrap_or(0),
                    context: tokens.context,
                    cost: *cost_usd,
                };
                t.input += turn.input;
                t.output += turn.output;
                t.cache_read += turn.cache_read;
                if tokens.context.is_some() {
                    t.context = tokens.context;
                }
                if tokens.context_window.is_some() {
                    t.context_window = tokens.context_window;
                }
                t.turns.push(turn);
            }
            ChatItem::Tool {
                name,
                result_tokens: Some(n),
                ..
            } if *n > 0 => {
                let (server, tool) = name
                    .strip_prefix("mcp__")
                    .and_then(|r| r.split_once("__"))
                    .map(|(s, t)| (Some(s.to_owned()), t.to_owned()))
                    .unwrap_or((None, name.clone()));
                let e = tools.entry(name.clone()).or_insert(ToolTotal {
                    name: tool,
                    server,
                    calls: 0,
                    tokens: 0,
                    largest: 0,
                });
                e.calls += 1;
                e.tokens += n;
                e.largest = e.largest.max(*n);
            }
            _ => {}
        }
    }
    t.tools = tools.into_values().collect();
    t.tools
        .sort_by(|a, b| b.tokens.cmp(&a.tokens).then(a.name.cmp(&b.name)));
    t
}

fn fill_level_of(p: f64) -> &'static str {
    if p >= 0.9 {
        "critical"
    } else if p >= 0.75 {
        "warning"
    } else {
        "normal"
    }
}

/// The meter's colour, as Claude Code's: warn from 75%, critical from 90%.
pub fn fill_level(tokens: u64, max: Option<u64>) -> &'static str {
    match max {
        Some(m) if m > 0 => fill_level_of(tokens as f64 / m as f64),
        _ => "normal",
    }
}

fn level_color(level: &str) -> u32 {
    match level {
        "critical" => 0xf14c4c,
        "warning" => 0xcca700,
        _ => 0x3794ff,
    }
}

// ── The report, asked of Claude Code ────────────────────────────────────────

pub struct Report {
    pub chat_id: String,
    /// How many turns the chat had when asked: a later turn makes the report stale.
    pub turns: usize,
    pub context: ContextUsage,
    pub usage: SessionUsage,
}

#[derive(Default)]
struct UsageState {
    report: Option<Report>,
    loading: bool,
    problem: Option<String>,
}

impl Global for UsageState {}

fn state(cx: &mut App) -> &mut UsageState {
    cx.default_global::<UsageState>()
}

fn chat_now(cx: &App) -> Option<(String, Vec<ChatItem>, bool, String)> {
    let c = cx.try_global::<Chat>()?;
    let s = c.session.read(cx);
    Some((
        s.id.clone(),
        s.transcript.items.clone(),
        s.busy,
        s.title.clone(),
    ))
}

/// Whether the open chat is Claude's and stays so: only Claude Code tells more than each turn's tokens.
fn asks_claude(cx: &mut App) -> bool {
    let session = super::session(cx);
    session.read(cx).engine(cx) == Engine::Claude && Engine::chosen(cx) == Engine::Claude
}

/// Asks Claude Code what fills the open chat's context and what the session used.
pub fn refresh(cx: &mut App) {
    if state(cx).loading {
        return;
    }
    let Some((chat_id, items, _, _)) = chat_now(cx) else {
        return;
    };
    let turns = totals(&items).turns.len();
    if !asks_claude(cx) {
        return;
    }
    let options = super::options(cx);
    let session = super::session(cx);
    let asked = session.update(cx, |s, cx| s.usage(&options, cx));
    let Some((context, usage)) = asked else {
        let st = state(cx);
        st.problem = Some("Claude Code could not start.".into());
        cx.refresh_windows();
        return;
    };
    {
        let st = state(cx);
        st.loading = true;
        st.problem = None;
    }
    cx.refresh_windows();
    let timer = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        let wait = async {
            let c = context
                .await
                .map_err(|_| "Claude Code stopped.".to_owned())??;
            let u = usage
                .await
                .map_err(|_| "Claude Code stopped.".to_owned())??;
            Ok::<_, String>((c, u))
        };
        let timeout = async {
            timer.timer(Duration::from_secs(30)).await;
            Err("Claude Code did not answer.".to_owned())
        };
        let answer = futures::future::select(Box::pin(wait), Box::pin(timeout))
            .await
            .factor_first()
            .0;
        cx.update(|cx| {
            let st = state(cx);
            st.loading = false;
            match answer {
                Ok((c, u)) => {
                    st.report = Some(Report {
                        chat_id,
                        turns,
                        context: parse_context(&c),
                        usage: parse_usage(&u),
                    })
                }
                Err(e) => st.problem = Some(e),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

pub struct Summary {
    pub text: String,
    pub tooltip: String,
    pub level: &'static str,
    pub tokens: u64,
    pub max: Option<u64>,
}

/// How full the context is: the report when it is about the chat as it is now, else the latest turn's numbers.
pub fn context_summary(cx: &App) -> Option<Summary> {
    let session = cx.try_global::<Chat>()?.session.read(cx);
    let t = fill(&session.transcript.items);
    let report = cx
        .try_global::<UsageState>()
        .and_then(|s| s.report.as_ref())
        .filter(|r| r.chat_id == session.id);
    let current = report.filter(|r| r.turns == t.turns && r.context.total > 0);
    let (tokens, max) = match current {
        Some(r) => (
            r.context.total,
            Some(r.context.max).filter(|m| *m > 0).or(t.context_window),
        ),
        None => (
            t.context?,
            t.context_window
                .or_else(|| report.map(|r| r.context.max).filter(|m| *m > 0)),
        ),
    };
    let level = fill_level(tokens, max);
    let text = match max {
        Some(m) => format!("{} / {}", format_tokens(tokens), format_tokens(m)),
        None => format_tokens(tokens),
    };
    let tooltip = match max {
        Some(m) => format!(
            "Context: {tokens} tokens of {m} ({}%)\nClick for Token Usage",
            tokens * 100 / m.max(1)
        ),
        None => format!("Context: {tokens} tokens\nClick for Token Usage"),
    };
    Some(Summary {
        text,
        tooltip,
        level,
        tokens,
        max,
    })
}

fn meter(value: f64, max: f64, color: u32, width: f32) -> AnyElement {
    let fill = if max > 0. {
        (value / max).clamp(0., 1.) as f32
    } else {
        0.
    };
    div()
        .w(px(width))
        .h(px(4.))
        .rounded(px(2.))
        .bg(theme::input_bg())
        .child(
            div()
                .h_full()
                .rounded(px(2.))
                .w(relative(fill))
                .bg(rgb(color)),
        )
        .into_any_element()
}

/// The context meter for the chat's header: click for Token Usage.
pub fn context_meter(cx: &App) -> Option<AnyElement> {
    let s = context_summary(cx)?;
    let color = level_color(s.level);
    let tip = s.tooltip.clone();
    Some(
        div()
            .id("chat-context")
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_pointer()
            .when(s.level != "normal", |d| d.text_color(rgb(color)))
            .child(icon(icons::DASHBOARD, px(13.)).text_color(theme::description_foreground()))
            .child(s.text)
            .when_some(s.max, |d, m| {
                d.child(meter(s.tokens as f64, m as f64, color, 40.))
            })
            .tooltip(move |w, cx| {
                gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
            })
            .on_click(|_, window, cx| commands::execute("workbench.action.chat.usage", window, cx))
            .into_any_element(),
    )
}

// ── The editor ──────────────────────────────────────────────────────────────

pub struct UsageEditor {
    focus: FocusHandle,
    /// MCP servers whose tools are listed.
    open: Vec<String>,
}

impl UsageEditor {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            open: Vec::new(),
        }
    }
}

impl Focusable for UsageEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A table row: the first cell takes the room, the rest are numbers on the right.
fn row(cells: Vec<AnyElement>, header: bool) -> gpui_kit::Div {
    let mut r = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .py(px(3.))
        .border_b_1()
        .border_color(theme::widget_border())
        .when(header, |d| {
            d.text_color(theme::description_foreground())
                .text_size(px(11.5))
        });
    for (i, c) in cells.into_iter().enumerate() {
        r = r.child(if i == 0 {
            div().flex_1().min_w_0().truncate().child(c)
        } else {
            div().w(px(78.)).flex_none().flex().justify_end().child(c)
        });
    }
    r
}

fn cell(text: impl Into<SharedString>) -> AnyElement {
    div().child(text.into()).into_any_element()
}

fn dim(text: impl Into<SharedString>) -> AnyElement {
    muted(text).into_any_element()
}

fn category_color(name: &str) -> u32 {
    match name {
        "System prompt" => 0xc586c0,
        "System tools" => 0x808080,
        "MCP tools" | "MCP server instructions" => 0x4ec9b0,
        "Memory files" => 0xd97757,
        "Skills" => 0xdcdcaa,
        "Custom agents" => 0x9cdcfe,
        "Autocompact buffer" => 0x3a3d41,
        _ => 0x569cd6,
    }
}

fn pct(part: u64, whole: u64) -> String {
    if whole == 0 {
        String::new()
    } else {
        format!("{}%", (part as f64 / whole as f64 * 100.).round())
    }
}

fn swatch(color: u32) -> AnyElement {
    div()
        .size(px(9.))
        .rounded(px(2.))
        .flex_none()
        .bg(rgb(color))
        .into_any_element()
}

fn named(glyph: Option<Glyph>, color: Option<u32>, text: impl Into<SharedString>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .when_some(color, |d, c| d.child(swatch(c)))
        .when_some(glyph, |d, g| {
            d.child(icon(g, px(14.)).text_color(theme::description_foreground()))
        })
        .child(div().truncate().child(text.into()))
        .into_any_element()
}

fn context_card(c: &ContextUsage) -> AnyElement {
    let used: Vec<_> = c
        .categories
        .iter()
        .filter(|x| x.2 != "deferred" && x.2 != "free")
        .collect();
    let max = c.max.max(1);
    let mut stack = div()
        .flex()
        .h(px(10.))
        .w_full()
        .rounded(px(3.))
        .overflow_hidden()
        .bg(theme::input_bg());
    for x in &used {
        stack = stack.child(
            div()
                .h_full()
                .w(relative(x.1 as f32 / max as f32))
                .bg(rgb(category_color(&x.0))),
        );
    }
    let mut table = div().flex().flex_col();
    for x in &used {
        table = table.child(row(
            vec![
                named(None, Some(category_color(&x.0)), x.0.clone()),
                cell(format_tokens(x.1)),
                dim(pct(x.1, max)),
            ],
            false,
        ));
    }
    for x in c.categories.iter().filter(|x| x.2 == "deferred") {
        table = table.child(
            row(
                vec![
                    named(None, Some(0x3a3d41), x.0.clone()),
                    dim(format_tokens(x.1)),
                    dim("not loaded"),
                ],
                false,
            )
            .text_color(theme::description_foreground()),
        );
    }
    let summary = format!(
        "{} of {} ({}%){}",
        format_tokens(c.total),
        format_tokens(c.max),
        c.percentage.round(),
        c.model
            .as_ref()
            .map(|m| format!(" · {m}"))
            .unwrap_or_default()
    );
    card(icons::LAYERS, "Context window")
        .child(muted(summary))
        .child(stack)
        .child(table)
        .when_some(c.auto_compact, |d, n| {
            d.child(muted(format!(
                "Claude Code summarizes the conversation (auto-compact) at {} tokens.",
                format_tokens(n)
            )))
        })
        .when_some(
            c.messages
                .as_ref()
                .filter(|m| m.tool_results + m.tool_calls + m.assistant + m.user > 0),
            |d, m| {
                d.child(muted(format!(
                    "Conversation: your messages {}, Claude's {}, tool calls {}, tool results {}{}.",
                    format_tokens(m.user),
                    format_tokens(m.assistant),
                    format_tokens(m.tool_calls),
                    format_tokens(m.tool_results),
                    if m.attachments > 0 {
                        format!(", attachments {}", format_tokens(m.attachments))
                    } else {
                        String::new()
                    }
                )))
            },
        )
        .into_any_element()
}

impl UsageEditor {
    fn mcp_card(&self, c: &ContextUsage, cx: &mut Context<Self>) -> Option<AnyElement> {
        if c.mcp_servers.is_empty() {
            return None;
        }
        let mut table = div().flex().flex_col().child(row(
            vec![
                cell("Server"),
                cell("Tools"),
                cell("Loaded"),
                cell("Deferred"),
            ],
            true,
        ));
        for s in &c.mcp_servers {
            let open = self.open.contains(&s.name);
            let name = s.name.clone();
            let dash = |n: u64| {
                if n > 0 {
                    format_tokens(n)
                } else {
                    "—".into()
                }
            };
            table = table.child(
                row(
                    vec![
                        named(
                            Some(if open {
                                icons::CHEVRON_DOWN
                            } else {
                                icons::CHEVRON_RIGHT
                            }),
                            None,
                            s.name.clone(),
                        ),
                        cell(s.tools.len().to_string()),
                        cell(dash(s.loaded_tokens)),
                        dim(dash(s.tokens - s.loaded_tokens)),
                    ],
                    false,
                )
                .id(SharedString::from(format!("usage-mcp-{}", s.name)))
                .cursor_pointer()
                .hover(|d| d.bg(theme::toolbar_hover()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(i) = this.open.iter().position(|n| *n == name) {
                        this.open.remove(i);
                    } else {
                        this.open.push(name.clone());
                    }
                    cx.notify();
                })),
            );
            if open {
                for t in &s.tools {
                    table = table.child(row(
                        vec![
                            div()
                                .pl(px(20.))
                                .font_family(theme::MONO_FONT)
                                .text_size(px(12.))
                                .child(t.0.clone())
                                .into_any_element(),
                            cell(""),
                            cell(if t.2 {
                                format_tokens(t.1)
                            } else {
                                String::new()
                            }),
                            dim(if t.2 {
                                String::new()
                            } else {
                                format_tokens(t.1)
                            }),
                        ],
                        false,
                    ));
                }
            }
        }
        Some(
            card(icons::PLUG, "MCP tool definitions")
                .child(muted("Loaded ones are sent with every request."))
                .child(table)
                .into_any_element(),
        )
    }
}

fn chat_card(t: &Totals, show_cost: bool) -> Option<AnyElement> {
    if t.turns.is_empty() {
        return None;
    }
    let n = t.turns.len();
    let summary = format!(
        "{n} turn{} · {} in · {} out{}",
        if n == 1 { "" } else { "s" },
        format_tokens(t.input),
        format_tokens(t.output),
        if t.input > 0 {
            format!(" · {} from cache", pct(t.cache_read, t.input))
        } else {
            String::new()
        }
    );
    let mut head = vec![
        cell("Turn"),
        cell("Input"),
        cell("Cache read"),
        cell("Cache write"),
        cell("Output"),
        cell("Context"),
    ];
    if show_cost {
        head.push(cell("Cost"));
    }
    let mut table = div().flex().flex_col().child(row(head, true));
    for (i, turn) in t.turns.iter().enumerate() {
        let mut cells = vec![
            div()
                .flex()
                .child(format!("{}", i + 1))
                .when_some(turn.duration_ms, |d, ms| {
                    d.child(muted(format!(" · {:.1}s", ms as f64 / 1000.)))
                })
                .into_any_element(),
            cell(format_tokens(turn.input)),
            dim(format_tokens(turn.cache_read)),
            dim(format_tokens(turn.cache_write)),
            cell(format_tokens(turn.output)),
            cell(turn.context.map(format_tokens).unwrap_or_default()),
        ];
        if show_cost {
            cells.push(cell(
                turn.cost.map(|c| format!("${c:.4}")).unwrap_or_default(),
            ));
        }
        table = table.child(row(cells, false));
    }
    Some(
        card(icons::COMMENT_DISCUSSION, "This chat")
            .child(muted(summary))
            .child(table)
            .child(muted(
                "Input counts everything sent with each request, cache included; cache reads cost about a tenth of uncached input.",
            ))
            .into_any_element(),
    )
}

fn tools_card(t: &Totals) -> Option<AnyElement> {
    let top = t.tools.first()?.tokens;
    let total: u64 = t.tools.iter().map(|x| x.tokens).sum();
    let mut table = div().flex().flex_col().child(row(
        vec![
            cell("Tool"),
            cell("Calls"),
            cell("Tokens"),
            cell("Largest"),
            cell(""),
        ],
        true,
    ));
    for x in t.tools.iter().take(30) {
        table = table.child(row(
            vec![
                div()
                    .flex()
                    .when_some(x.server.clone(), |d, s| d.child(muted(format!("{s}: "))))
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(12.))
                            .child(x.name.clone()),
                    )
                    .into_any_element(),
                cell(x.calls.to_string()),
                cell(format_tokens(x.tokens)),
                dim(format_tokens(x.largest)),
                meter(x.tokens as f64, top as f64, 0x3794ff, 70.),
            ],
            false,
        ));
    }
    Some(
        card(icons::TOOLS, "Tool results in this chat")
            .child(muted(format!("≈ {} tokens (estimated)", format_tokens(total))))
            .child(table)
            .child(muted(
                "Each result stays in the context, and is read again by every later request, until the conversation is compacted.",
            ))
            .into_any_element(),
    )
}

fn session_cards(u: &SessionUsage, subscription: bool) -> Vec<AnyElement> {
    let mut out = Vec::new();
    if !u.rate_limits.is_empty() {
        let mut c = card(icons::PULSE, "Plan limits");
        if let Some(s) = &u.subscription {
            c = c.child(muted(format!("Claude {s}")));
        }
        for l in &u.rate_limits {
            c = c.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .child(l.label.clone())
                            .child(muted(format!(
                                "{}%{}",
                                l.percent.round(),
                                l.resets_at
                                    .as_ref()
                                    .map(|r| format!(" · resets {r}"))
                                    .unwrap_or_default()
                            ))),
                    )
                    .child(meter(l.percent, 100., level_color(&l.severity), 680.)),
            );
        }
        out.push(c.into_any_element());
    }
    if !u.models.is_empty() {
        let mut table = div().flex().flex_col().child(row(
            vec![
                cell("Model"),
                cell("Input"),
                cell("Cache read"),
                cell("Cache write"),
                cell("Output"),
                cell("Cost"),
            ],
            true,
        ));
        for m in &u.models {
            table = table.child(row(
                vec![
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(12.))
                        .child(m.model.clone())
                        .into_any_element(),
                    cell(format_tokens(m.input)),
                    dim(format_tokens(m.cache_read)),
                    dim(format_tokens(m.cache_write)),
                    cell(format_tokens(m.output)),
                    cell(format!("${:.4}", m.cost)),
                ],
                false,
            ));
        }
        let note = format!(
            "Since Claude Code started for this chat{}",
            if u.cost > 0. {
                format!(
                    " · ${:.4}{}",
                    u.cost,
                    if subscription {
                        " at API prices (your plan covers it)"
                    } else {
                        ""
                    }
                )
            } else {
                String::new()
            }
        );
        out.push(
            card(icons::SPARKLE, "Session")
                .child(muted(note))
                .child(table)
                .when(u.lines_added + u.lines_removed > 0, |d| {
                    d.child(muted(format!(
                        "Lines changed: +{} −{}.",
                        u.lines_added, u.lines_removed
                    )))
                })
                .into_any_element(),
        );
    }
    out
}

fn extras_card(c: &ContextUsage) -> Option<AnyElement> {
    if c.memory_files.is_empty() && c.skills.is_empty() {
        return None;
    }
    let mut table = div().flex().flex_col();
    for (path, tokens) in &c.memory_files {
        let p = path.clone();
        table = table.child(
            row(
                vec![
                    named(Some(icons::FILE), None, path.clone()),
                    cell(format_tokens(*tokens)),
                ],
                false,
            )
            .id(SharedString::from(format!("usage-file-{path}")))
            .cursor_pointer()
            .hover(|d| d.bg(theme::toolbar_hover()))
            .on_click(move |_, window, cx| {
                crate::contrib::files::open_file(std::path::Path::new(&p), true, window, cx)
            }),
        );
    }
    for (name, tokens) in c.skills.iter().take(15) {
        table = table.child(row(
            vec![
                named(
                    Some(icons::LIGHTBULB),
                    None,
                    format!("{name} (description)"),
                ),
                cell(format_tokens(*tokens)),
            ],
            false,
        ));
    }
    Some(
        card(icons::BOOK, "Instructions and skills")
            .child(table)
            .into_any_element(),
    )
}

impl Render for UsageEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some((chat_id, items, busy, title)) = chat_now(cx) else {
            return page("usage", "Token Usage", "").into_any_element();
        };
        let t = totals(&items);
        let engine = super::session(cx).read(cx).engine(cx);
        let claude = asks_claude(cx);
        let st = cx.default_global::<UsageState>();
        let stale = st
            .report
            .as_ref()
            .is_none_or(|r| r.chat_id != chat_id || r.turns != t.turns.len());
        let ask = claude && stale && !busy && !st.loading && st.problem.is_none();
        let loading = st.loading;
        let problem = st.problem.clone();
        // Asks when opened, and again after each turn while open.
        if ask {
            cx.defer(refresh);
        }
        let account = configuration::get_string(cx, "chat.claude.account");
        let show_cost = account == "apiKey" && engine == Engine::Claude;
        let st = cx.global::<UsageState>();
        let current = st
            .report
            .as_ref()
            .filter(|r| r.chat_id == chat_id)
            .map(|r| r.context.clone());
        let mut body = div().px(px(32.)).pb(px(32.)).max_w(px(900.)).mx_auto();
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .mb(px(12.))
                .child(muted(title))
                .child(div().flex_1())
                .child(
                    button(
                        "usage-refresh",
                        if loading { "Asking…" } else { "Refresh" },
                        false,
                    )
                    .on_click(|_, _, cx| {
                        cx.default_global::<UsageState>().problem = None;
                        refresh(cx)
                    }),
                ),
        );
        if engine != Engine::Claude {
            body = body.child(muted(format!(
                "What {} reported with each turn. What fills the context, by kind, is known for Claude only.",
                engine.program()
            )));
        }
        if let Some(p) = problem.filter(|_| claude) {
            body = body.child(
                div()
                    .mb(px(12.))
                    .text_color(rgb(0xf48771))
                    .child(format!("Claude Code did not report usage: {p}")),
            );
        }
        if let Some(c) = current {
            body = body.child(context_card(&c));
            if let Some(m) = self.mcp_card(&c, cx) {
                body = body.child(m);
            }
        }
        body = body
            .children(chat_card(&t, show_cost))
            .children(tools_card(&t));
        let st = cx.global::<UsageState>();
        if let Some(r) = st.report.as_ref().filter(|r| r.chat_id == chat_id) {
            body = body
                .children(session_cards(&r.usage, !show_cost))
                .children(extras_card(&r.context));
        } else if loading {
            body = body.child(muted("Asking Claude Code…"));
        } else if t.turns.is_empty() {
            body = body.child(muted(
                "Nothing yet: send a message, then this shows where its tokens went.",
            ));
        }
        page(
            "usage",
            "Token Usage",
            "What fills the context window is sent with every request, so trimming it (fewer loaded MCP tools, shorter instructions, smaller tool results) lowers the cost of every turn.",
        )
        .track_focus(&self.focus)
        .child(body)
        .into_any_element()
    }
}

/// Opens Token Usage.
pub fn open(window: &mut Window, cx: &mut App) {
    let input = crate::platform::contributions::EditorInput {
        type_id: USAGE,
        resource: USAGE.into(),
        title: "Token Usage".into(),
        icon: icons::DASHBOARD,
        description: None,
    };
    crate::workbench::editors::open_editor(input, true, window, cx);
}

pub fn activate(cx: &mut App) {
    use crate::platform::contributions::{self, Alignment, EditorInstance, StatusItem};
    use std::rc::Rc;
    contributions::register_editor_type(cx, USAGE, |_, _, cx| {
        EditorInstance::new(cx.new(UsageEditor::new))
    });
    commands::register(
        cx,
        commands::Command::new("workbench.action.chat.usage", "Token Usage", open).category("Chat"),
    );
    contributions::register_status_item(
        cx,
        StatusItem {
            id: "chat.context",
            alignment: Alignment::Right,
            priority: 50,
            text: Rc::new(|cx| context_summary(cx).map(|s| s.text.into())),
            command: Some("workbench.action.chat.usage"),
            tooltip: Some("Token Usage: how full the chat's context is"),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_token_counts_as_the_web_build() {
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(1234), "1.2k");
        assert_eq!(format_tokens(1000), "1k");
        assert_eq!(format_tokens(12_345), "12k");
        assert_eq!(format_tokens(1_234_567), "1.23M");
        assert_eq!(format_tokens(20_000_000), "20M");
    }

    #[test]
    fn reads_the_context_report_by_server() {
        let c = parse_context(&json!({
            "model": "claude-opus-5-5", "totalTokens": 30000, "maxTokens": 200000, "percentage": 15,
            "categories": [{"name": "System prompt", "tokens": 3000}, {"name": "MCP tools", "tokens": 900, "isDeferred": true}],
            "mcpTools": [
                {"serverName": "studio", "name": "mcp__studio__ui_click", "tokens": 300},
                {"serverName": "studio", "name": "mcp__studio__ui_type", "tokens": 600, "isLoaded": false},
            ],
        }));
        assert_eq!(c.categories[1].2, "deferred");
        assert_eq!(c.mcp_servers[0].tokens, 900);
        assert_eq!(c.mcp_servers[0].loaded_tokens, 300);
        assert_eq!(c.mcp_servers[0].tools[0].0, "ui_type");
    }

    #[test]
    fn adds_up_turns_and_tool_results() {
        use super::super::transcript::{ToolStatus, TurnTokens};
        let items = vec![
            ChatItem::Tool {
                id: "t".into(),
                name: "mcp__studio__ui_screenshot".into(),
                input: json!({}),
                status: ToolStatus::Done,
                result: None,
                parent: None,
                result_tokens: Some(400),
            },
            ChatItem::Result {
                id: "r".into(),
                is_error: false,
                text: None,
                cost_usd: None,
                duration_ms: None,
                input_tokens: Some(1000),
                output_tokens: Some(50),
                tokens: TurnTokens {
                    cache_read: Some(800),
                    context: Some(1050),
                    context_window: Some(200_000),
                    ..Default::default()
                },
            },
        ];
        let t = totals(&items);
        assert_eq!(t.turns.len(), 1);
        assert_eq!(t.context, Some(1050));
        assert_eq!(t.tools[0].server.as_deref(), Some("studio"));
        assert_eq!(t.tools[0].name, "ui_screenshot");
        assert_eq!(fill_level(180_000, Some(200_000)), "critical");
    }
}
