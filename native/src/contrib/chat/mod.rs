//! The chat (`web/src/contrib/chat`): Claude, in the secondary side bar as VS Code's chat. Claude Code runs in the
//! open folder with the user's own login; its replies stream in as Markdown, tool calls show as cards with their
//! input and result, approvals it asks for are answered in the chat (Allow, Always Allow, Deny; questions and plans
//! get their own cards), and the input picks the model, effort and what Claude may do without asking.

mod accounts;
mod claude_info;
mod customizations;
mod display;
mod mcp;
mod session;
pub mod studio;
mod transcript;
pub mod ui_control;
mod usage;

use std::collections::{HashMap, HashSet};

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, ParentElement, Render, Rgba, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        input::{InputEvent, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        text::TextView,
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};
use serde_json::{Value, json};

use crate::{
    base::{
        icons::{self, icon},
        storage,
    },
    platform::{
        commands::{self, Command, RunCommand},
        configuration::{self, Kind, Section, Setting},
        contributions::{self, Location, View, ViewContainer},
    },
    theme,
    workbench::{
        self,
        quick_input::{self, QuickPickItem},
    },
};
use display::{describe_tool, edit_diff, permission_question};
use session::{ChatSession, Decision, Options};
use transcript::{Answer, ChatItem, ToolStatus};

const CONTAINER: &str = "chat";

/// The open chat and its view.
struct Chat {
    session: Entity<ChatSession>,
    view: Option<Entity<ChatView>>,
}

impl Global for Chat {}

/// The open chat: the last one opened, else a new one.
fn session(cx: &mut App) -> Entity<ChatSession> {
    if let Some(c) = cx.try_global::<Chat>() {
        return c.session.clone();
    }
    let id = storage::get_string("chat.active")
        .filter(|id| session::is_chat_id(id))
        .unwrap_or_else(session::new_id);
    let session = cx.new(|_| ChatSession::load(&id));
    cx.set_global(Chat {
        session: session.clone(),
        view: None,
    });
    session
}

fn open(id: String, cx: &mut App) {
    let current = session(cx);
    current.update(cx, |s, _| {
        s.save();
        s.stop();
    });
    storage::set("chat.active", id.as_str());
    let session = cx.new(|_| ChatSession::load(&id));
    let view = cx.global::<Chat>().view.clone();
    cx.global_mut::<Chat>().session = session.clone();
    if let Some(view) = view {
        view.update(cx, |v, cx| v.attach(session, cx));
    }
    cx.refresh_windows();
}

fn show(window: &mut Window, cx: &mut App) {
    workbench::update(cx, |wb, cx| wb.show_auxiliary_container(CONTAINER, cx));
    if let Some(view) = cx.try_global::<Chat>().and_then(|c| c.view.clone()) {
        let input = view.read(cx).input.clone();
        input.update(cx, |s, cx| s.focus(window, cx));
    }
}

/// The options a message goes with: the chat's settings, in the open folder.
fn options(cx: &App) -> Options {
    let path = configuration::get_string(cx, "chat.claude.path");
    Options {
        cwd: crate::contrib::files::folder(cx),
        model: configuration::get_string(cx, "chat.claude.model").to_string(),
        effort: configuration::get_string(cx, "chat.claude.effort").to_string(),
        permission_mode: configuration::get_string(cx, "chat.claude.permissionMode").to_string(),
        claude_path: (!path.is_empty()).then(|| path.to_string().into()),
        mcp_config: app_servers(cx),
        disallowed: disabled_servers(cx)
            .into_iter()
            .filter(|n| n != "studio")
            .map(|n| format!("mcp__{n}"))
            .collect(),
        auth: accounts::chat_auth(cx),
        account: configuration::get_string(cx, "chat.claude.account").to_string(),
    }
}

fn disabled_servers(cx: &App) -> Vec<String> {
    configuration::get(cx, "chat.disabledMcpServers")
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// The MCP servers Code Designer adds to every chat, as Claude Code's --mcp-config takes them: studio (this
/// executable in its MCP mode, told where the app listens) and each emulator's debugger whose path is set. Servers
/// the user switched off (chat.disabledMcpServers, MCP Servers' In chat) are not started at all.
fn app_servers(cx: &App) -> Option<String> {
    let off = disabled_servers(cx);
    let mut servers = serde_json::Map::new();
    if let (Some(server), Ok(exe)) = (ui_control::server(cx), std::env::current_exe())
        && !off.iter().any(|n| n == "studio")
    {
        servers.insert(
            "studio".into(),
            json!({
                "command": exe.to_string_lossy(),
                "args": ["--mcp-studio", "--port", server.port.to_string()],
                "env": { "CDS_STUDIO_TOKEN": server.token },
            }),
        );
    }
    for (name, command, args, _) in crate::contrib::console::emulator_mcp_servers(cx) {
        if !off.contains(&name) {
            servers.insert(name, json!({ "command": command, "args": args }));
        }
    }
    (!servers.is_empty()).then(|| json!({ "mcpServers": servers }).to_string())
}

pub struct ChatView {
    session: Entity<ChatSession>,
    input: Entity<TextareaState>,
    scroll: ScrollHandle,
    /// Tool cards and thinking opened by the user.
    open: HashSet<String>,
    /// A question card's choices: permission id → question → labels.
    choices: HashMap<String, HashMap<String, Vec<String>>>,
    seen: usize,
    _subscriptions: Vec<Subscription>,
}

impl ChatView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 12)
                .submit_on_enter(true)
                .placeholder("Ask Claude, or type / for commands")
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send(window, cx);
            }
        });
        let session = session(cx);
        let mut view = Self {
            session: session.clone(),
            input,
            scroll: ScrollHandle::new(),
            open: HashSet::new(),
            choices: HashMap::new(),
            seen: 0,
            _subscriptions: vec![enter],
        };
        view.attach(session, cx);
        view
    }

    fn attach(&mut self, session: Entity<ChatSession>, cx: &mut Context<Self>) {
        self._subscriptions.truncate(1);
        self._subscriptions
            .push(cx.observe(&session, |_, _, cx| cx.notify()));
        self.session = session;
        self.seen = 0;
        self.open.clear();
        self.choices.clear();
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let options = options(cx);
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        storage::set("chat.active", self.session.read(cx).id.as_str());
        self.session.update(cx, |s, cx| s.send(text, options, cx));
        self.scroll.scroll_to_bottom();
    }

    fn answer(
        &mut self,
        id: &str,
        decision: Decision,
        mode: Option<&'static str>,
        message: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        let answers = self.choices.remove(id).map(|by_question| {
            by_question
                .into_iter()
                .map(|(q, labels)| (q, Value::String(labels.join(", "))))
                .collect::<serde_json::Map<_, _>>()
        });
        let id = id.to_owned();
        self.session.update(cx, |s, cx| {
            s.answer(&id, decision, answers, mode, message, cx)
        });
    }
}

impl Focusable for ChatView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }
}

// ── Pieces ──────────────────────────────────────────────────────────────────

fn muted() -> Rgba {
    theme::description_foreground()
}

fn mono_block(text: String) -> gpui_kit::Div {
    div()
        .px(px(8.))
        .py(px(6.))
        .rounded(px(4.))
        .bg(theme::editor_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(12.))
        .child(text)
}

fn button(
    id: impl Into<SharedString>,
    label: &'static str,
    primary: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(gpui_kit::ElementId::Name(id.into()))
        .px(px(10.))
        .py(px(3.))
        .rounded(px(2.))
        .text_size(px(12.))
        .when(primary, |d| {
            d.bg(theme::button_bg())
                .text_color(theme::button_fg())
                .hover(|s| s.bg(theme::button_hover()))
        })
        .when(!primary, |d| {
            d.bg(theme::input_bg())
                .text_color(theme::foreground())
                .hover(|s| s.bg(theme::dropdown_border()))
        })
        .child(label)
}

fn markdown(id: impl Into<SharedString>, text: &str) -> AnyElement {
    TextView::markdown(gpui_kit::ElementId::Name(id.into()), text.to_owned())
        .selectable(true)
        .text_size(px(13.))
        .into_any_element()
}

fn diff_lines(lines: Vec<(bool, String)>) -> gpui_kit::Div {
    const MAX: usize = 60;
    let more = lines.len().saturating_sub(MAX);
    div()
        .py(px(4.))
        .rounded(px(4.))
        .bg(theme::editor_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(12.))
        .children(lines.into_iter().take(MAX).map(|(added, text)| {
            div()
                .px(px(8.))
                .whitespace_nowrap()
                .overflow_hidden()
                .bg(if added {
                    rgba(0x2ea04326)
                } else {
                    rgba(0xf8514926)
                })
                .text_color(if added { rgb(0xa8e3b0) } else { rgb(0xffb3ae) })
                .child(format!("{} {text}", if added { '+' } else { '-' }))
        }))
        .when(more > 0, |d| {
            d.child(
                div()
                    .px(px(8.))
                    .text_color(muted())
                    .child(format!("… {more} more lines")),
            )
        })
}

fn status_mark(status: ToolStatus) -> AnyElement {
    match status {
        ToolStatus::Running => icon(icons::LOADING, px(14.))
            .text_color(muted())
            .into_any_element(),
        ToolStatus::Done => icon(icons::CHECK, px(14.))
            .text_color(rgb(0x89d185))
            .into_any_element(),
        ToolStatus::Error => icon(icons::CLOSE, px(14.))
            .text_color(rgb(0xf48771))
            .into_any_element(),
    }
}

fn pretty_input(input: &Value) -> String {
    match input.get("command").and_then(Value::as_str) {
        Some(command) => command.to_owned(),
        None => serde_json::to_string_pretty(input).unwrap_or_default(),
    }
}

fn duration(ms: u64) -> String {
    if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.)
    } else {
        format!("{}m {}s", ms / 60_000, ms / 1000 % 60)
    }
}

fn count(n: u64) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.)
    } else {
        n.to_string()
    }
}

// ── The view ────────────────────────────────────────────────────────────────

impl ChatView {
    fn render_item(&mut self, item: &ChatItem, cx: &mut Context<Self>) -> Option<AnyElement> {
        Some(match item {
            ChatItem::User { id, text, queued } => {
                let id = id.clone();
                div()
                    .flex()
                    .justify_end()
                    .child(
                        div()
                            .max_w(gpui_kit::relative(0.88))
                            .px(px(12.))
                            .py(px(8.))
                            .rounded_tl(px(10.))
                            .rounded_tr(px(10.))
                            .rounded_bl(px(10.))
                            .rounded_br(px(2.))
                            .bg(theme::input_bg())
                            .border_1()
                            .border_color(theme::input_border())
                            .when(*queued, |d| d.opacity(0.7))
                            .child(text.clone())
                            .when(*queued, |d| {
                                d.child(
                                    div()
                                        .mt(px(4.))
                                        .flex()
                                        .gap(px(6.))
                                        .text_size(px(11.))
                                        .text_color(muted())
                                        .child("Queued: sent when Claude finishes")
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("unqueue-{id}")))
                                                .text_color(theme::text_link())
                                                .cursor_pointer()
                                                .child("Remove")
                                                .on_click(cx.listener(
                                                    move |this, _: &ClickEvent, _, cx| {
                                                        this.session
                                                            .update(cx, |s, cx| s.unqueue(&id, cx))
                                                    },
                                                )),
                                        ),
                                )
                            }),
                    )
                    .into_any_element()
            }
            ChatItem::Text { id, text, parent } => div()
                .when(parent.is_some(), |d| d.ml(px(18.)))
                .child(markdown(format!("md-{id}"), text))
                .into_any_element(),
            ChatItem::Thinking { id, text, .. } => {
                let open = self.open.contains(id);
                let key = id.clone();
                div()
                    .text_size(px(12.))
                    .text_color(muted())
                    .child(
                        div()
                            .id(SharedString::from(format!("think-{id}")))
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::foreground()))
                            .child(
                                icon(
                                    if open {
                                        icons::CHEVRON_DOWN
                                    } else {
                                        icons::CHEVRON_RIGHT
                                    },
                                    px(14.),
                                )
                                .text_color(muted()),
                            )
                            .child("Thinking")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if !this.open.remove(&key) {
                                    this.open.insert(key.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .when(open, |d| {
                        d.child(
                            div()
                                .mt(px(4.))
                                .ml(px(6.))
                                .pl(px(10.))
                                .border_l_2()
                                .border_color(theme::widget_border())
                                .italic()
                                .child(text.clone()),
                        )
                    })
                    .into_any_element()
            }
            ChatItem::Tool {
                id,
                name,
                input,
                status,
                result,
                parent,
                ..
            } => {
                if name == "TodoWrite" {
                    return Some(self.render_todos(input));
                }
                let d = describe_tool(name, input);
                let open = self.open.contains(id);
                let key = id.clone();
                let diff = edit_diff(input);
                div()
                    .when(parent.is_some(), |d| d.ml(px(18.)))
                    .border_1()
                    .border_color(theme::widget_border())
                    .rounded(px(6.))
                    .bg(rgba(0xffffff05))
                    .overflow_hidden()
                    .child(
                        div()
                            .id(SharedString::from(format!("tool-{id}")))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(px(12.))
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::list_hover()))
                            .child(icon(d.icon, px(14.)).text_color(theme::foreground()))
                            .child(div().whitespace_nowrap().child(d.verb.clone()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .font_family(theme::MONO_FONT)
                                    .text_color(muted())
                                    .child(d.target.clone().unwrap_or_default()),
                            )
                            .child(status_mark(*status))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if !this.open.remove(&key) {
                                    this.open.insert(key.clone());
                                }
                                cx.notify();
                            })),
                    )
                    .when(open, |el| {
                        let label = |t: &'static str| {
                            div()
                                .mt(px(6.))
                                .mb(px(2.))
                                .text_size(px(11.))
                                .text_color(muted())
                                .child(t.to_uppercase())
                        };
                        el.child(
                            div()
                                .px(px(8.))
                                .pb(px(8.))
                                .child(label("Input"))
                                .child(match diff {
                                    Some(lines) => diff_lines(lines),
                                    None => mono_block(pretty_input(input)),
                                })
                                .when_some(result.clone(), |el, r| {
                                    el.child(label("Result")).child(
                                        div()
                                            .id(SharedString::from(format!("result-{id}")))
                                            .max_h(px(260.))
                                            .overflow_y_scroll()
                                            .child(mono_block(if r.is_empty() {
                                                "(no output)".into()
                                            } else {
                                                r
                                            })),
                                    )
                                }),
                        )
                    })
                    .into_any_element()
            }
            ChatItem::Permission {
                id,
                tool_name,
                input,
                status,
            } => match tool_name.as_str() {
                "AskUserQuestion" => self.render_question(id, input, *status, cx),
                "ExitPlanMode" => self.render_plan(id, input, *status, cx),
                _ => self.render_permission(id, tool_name, input, *status, cx),
            },
            ChatItem::Result {
                is_error,
                text,
                cost_usd,
                duration_ms,
                input_tokens,
                output_tokens,
                ..
            } => {
                if *is_error {
                    return Some(notice(
                        true,
                        text.as_deref().unwrap_or("The request failed."),
                    ));
                }
                let parts: Vec<String> = [
                    duration_ms.map(duration),
                    input_tokens.map(|n| format!("{} in", count(n))),
                    output_tokens.map(|n| format!("{} out", count(n))),
                    cost_usd.map(|c| format!("${c:.3}")),
                ]
                .into_iter()
                .flatten()
                .collect();
                div()
                    .flex()
                    .justify_end()
                    .text_size(px(11.))
                    .text_color(muted())
                    .child(parts.join(" · "))
                    .into_any_element()
            }
            ChatItem::Hook {
                event,
                name,
                status,
                output,
                ..
            } => div()
                .border_1()
                .border_dashed()
                .border_color(if *status == ToolStatus::Error {
                    rgb(0xf48771)
                } else {
                    theme::widget_border()
                })
                .rounded(px(6.))
                .overflow_hidden()
                .text_size(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(4.))
                        .child(icon(icons::PLUG, px(14.)).text_color(theme::foreground()))
                        .child(format!("Hook {event}"))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_color(muted())
                                .child(name.clone()),
                        )
                        .child(status_mark(*status)),
                )
                .when_some(output.clone(), |d, o| {
                    d.child(
                        div()
                            .px(px(8.))
                            .py(px(6.))
                            .bg(rgba(0x00000030))
                            .font_family(theme::MONO_FONT)
                            .child(o),
                    )
                })
                .into_any_element(),
            ChatItem::Notice { error, text, .. } => notice(*error, text),
            ChatItem::Other { .. } => return None,
        })
    }

    fn render_todos(&self, input: &Value) -> AnyElement {
        let todos = input
            .get("todos")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        div()
            .border_1()
            .border_color(theme::widget_border())
            .rounded(px(6.))
            .px(px(10.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(3.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(icon(icons::CHECKLIST, px(14.)).text_color(theme::foreground()))
                    .child("Plan"),
            )
            .children(todos.iter().map(|t| {
                let status = t.get("status").and_then(Value::as_str).unwrap_or("pending");
                let text = t
                    .get("content")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                let (glyph, colour) = match status {
                    "completed" => (icons::CHECK, rgb(0x89d185)),
                    "in_progress" => (icons::ARROW_RIGHT, theme::focus_border()),
                    _ => (icons::CIRCLE_FILLED, muted()),
                };
                div()
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .when(status == "completed", |d| {
                        d.text_color(muted()).line_through()
                    })
                    .when(status == "in_progress", |d| {
                        d.font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    })
                    .child(icon(glyph, px(14.)).text_color(colour))
                    .child(text)
            }))
            .into_any_element()
    }

    fn permission_card(status: Answer) -> gpui_kit::Div {
        div()
            .border_1()
            .border_color(if status == Answer::Pending {
                theme::focus_border()
            } else {
                theme::widget_border()
            })
            .when(status != Answer::Pending, |d| d.opacity(0.85))
            .rounded(px(6.))
            .p(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
    }

    fn answered(status: Answer) -> gpui_kit::Div {
        div()
            .text_size(px(12.))
            .text_color(muted())
            .child(if status == Answer::Allowed {
                "Allowed"
            } else {
                "Denied"
            })
    }

    fn render_permission(
        &mut self,
        id: &str,
        tool: &str,
        input: &Value,
        status: Answer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let d = describe_tool(tool, input);
        let (a, b, c) = (id.to_owned(), id.to_owned(), id.to_owned());
        Self::permission_card(status)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(icon(d.icon, px(14.)).text_color(theme::foreground()))
                    .child(permission_question(tool, input)),
            )
            .child(match edit_diff(input) {
                Some(lines) => diff_lines(lines),
                None => mono_block(pretty_input(input)),
            })
            .child(if status == Answer::Pending {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(button(format!("allow-{a}"), "Allow", true).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.answer(&a, Decision::Allow, None, None, cx)
                    })))
                    .child(
                        button(format!("always-{b}"), "Always Allow", false)
                            .tooltip(|w, cx| Tooltip::new("Allow this (this command, or this tool) for the rest of the chat").build(w, cx))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.answer(&b, Decision::Always, None, None, cx))),
                    )
                    .child(button(format!("deny-{c}"), "Deny", false).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.answer(&c, Decision::Deny, None, None, cx)
                    })))
            } else {
                Self::answered(status)
            })
            .into_any_element()
    }

    /// AskUserQuestion: each question with its options to pick, then Submit (or Skip).
    fn render_question(
        &mut self,
        id: &str,
        input: &Value,
        status: Answer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let questions = input
            .get("questions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let chosen = self.choices.get(id).cloned().unwrap_or_default();
        let all_answered = questions.iter().all(|q| {
            q.get("question")
                .and_then(Value::as_str)
                .is_some_and(|text| chosen.get(text).is_some_and(|l| !l.is_empty()))
        });
        let mut card = Self::permission_card(status).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(icon(icons::COMMENT_DISCUSSION, px(14.)).text_color(theme::foreground()))
                .child("Claude has a question"),
        );
        for (qi, q) in questions.iter().enumerate() {
            let text = q
                .get("question")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let multi = q
                .get("multiSelect")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let options = q
                .get("options")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let picked = chosen.get(&text).cloned().unwrap_or_default();
            card = card.child(div().child(text.clone())).child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .children(options.iter().enumerate().map(|(oi, o)| {
                        let label = o
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let description = o
                            .get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_owned();
                        let on = picked.contains(&label);
                        let (pid, q_text, l) = (id.to_owned(), text.clone(), label.clone());
                        div()
                            .id(SharedString::from(format!("q-{id}-{qi}-{oi}")))
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(if on {
                                theme::focus_border()
                            } else {
                                theme::widget_border()
                            })
                            .when(on, |d| d.bg(rgba(0x0078d41f)))
                            .when(status == Answer::Pending, |d| {
                                d.cursor_pointer().hover(|s| s.bg(theme::list_hover()))
                            })
                            .child(
                                div()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_size(px(12.5))
                                    .child(label.clone()),
                            )
                            .when(!description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted())
                                        .child(description),
                                )
                            })
                            .when(status == Answer::Pending, |d| {
                                d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    let labels = this
                                        .choices
                                        .entry(pid.clone())
                                        .or_default()
                                        .entry(q_text.clone())
                                        .or_default();
                                    if multi {
                                        if let Some(i) = labels.iter().position(|x| *x == l) {
                                            labels.remove(i);
                                        } else {
                                            labels.push(l.clone());
                                        }
                                    } else {
                                        *labels = vec![l.clone()];
                                    }
                                    cx.notify();
                                }))
                            })
                    })),
            );
        }
        let (a, b) = (id.to_owned(), id.to_owned());
        card.child(if status == Answer::Pending {
            div()
                .flex()
                .gap(px(6.))
                .child(
                    button(format!("submit-{a}"), "Submit", true)
                        .when(!all_answered, |d| d.opacity(0.5))
                        .when(all_answered, |d| {
                            d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.answer(&a, Decision::Allow, None, None, cx)
                            }))
                        }),
                )
                .child(
                    button(format!("skip-{b}"), "Skip", false).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.answer(
                                &b,
                                Decision::Deny,
                                None,
                                Some(
                                    "The user skipped the question; go on with your best judgment.",
                                ),
                                cx,
                            )
                        },
                    )),
                )
        } else {
            Self::answered(status)
        })
        .into_any_element()
    }

    /// ExitPlanMode: the plan, then Approve (asking before edits, or accepting them) or Keep Planning.
    fn render_plan(
        &mut self,
        id: &str,
        input: &Value,
        status: Answer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let plan = input
            .get("plan")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let (a, b, c) = (id.to_owned(), id.to_owned(), id.to_owned());
        Self::permission_card(status)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(icon(icons::CHECKLIST, px(14.)).text_color(theme::foreground()))
                    .child("Claude's plan"),
            )
            .child(markdown(format!("plan-{id}"), &plan))
            .child(if status == Answer::Pending {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .child(
                        button(format!("approve-{a}"), "Approve", true).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                configuration::update(
                                    cx,
                                    "chat.claude.permissionMode",
                                    json!("ask"),
                                );
                                this.answer(&a, Decision::Allow, Some("default"), None, cx)
                            },
                        )),
                    )
                    .child(
                        button(format!("accept-{b}"), "Approve and Accept Edits", false).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                configuration::update(
                                    cx,
                                    "chat.claude.permissionMode",
                                    json!("acceptEdits"),
                                );
                                this.answer(&b, Decision::Allow, Some("acceptEdits"), None, cx)
                            }),
                        ),
                    )
                    .child(
                        button(format!("keep-{c}"), "Keep Planning", false).on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.answer(&c, Decision::Deny, None, None, cx)
                            },
                        )),
                    )
            } else {
                Self::answered(status)
            })
            .into_any_element()
    }

    fn render_input(&mut self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let picker = |id: &'static str,
                      key: &'static str,
                      choices: Vec<(String, String)>,
                      tip: String,
                      cx: &App| {
            let current = configuration::get_string(cx, key).to_string();
            let label = choices
                .iter()
                .find(|c| c.0 == current)
                .map(|c| c.1.clone())
                .unwrap_or(current.clone());
            gpui_kit::component::button::Button::new(id)
                .label(label)
                .dropdown_caret(true)
                .ghost()
                .xsmall()
                .text_color(muted())
                .tooltip(tip)
                .dropdown_menu(move |mut menu, _, _| {
                    for (value, title) in &choices {
                        let v = value.clone();
                        menu = menu.item(
                            PopupMenuItem::new(title.clone())
                                .checked(*value == current)
                                .on_click(move |_, _, cx| {
                                    configuration::update(cx, key, json!(v));
                                }),
                        );
                    }
                    menu
                })
        };
        use gpui_kit::component::Sizable;
        use gpui_kit::component::button::ButtonVariants;
        // The account's models as Claude Code lists them (Opus · claude-opus-5-5), the chosen one kept when it is
        // not listed; the effort levels the chosen model takes.
        claude_info::ensure(cx);
        let models = claude_info::models(cx);
        let current = configuration::get_string(cx, "chat.claude.model").to_string();
        let current = if current.is_empty() {
            "default".to_owned()
        } else {
            current
        };
        let mut model_choices: Vec<(String, String)> = models
            .iter()
            .map(|m| {
                let label = if m.resolved != m.display_name {
                    format!("{} · {}", m.display_name, m.resolved)
                } else {
                    m.display_name.clone()
                };
                (m.value.clone(), label)
            })
            .collect();
        if !model_choices.iter().any(|c| c.0 == current) {
            let label = if current == "default" {
                "Default model".to_owned()
            } else {
                current.clone()
            };
            model_choices.push((current.clone(), label));
        }
        let chosen = models.iter().find(|m| m.value == current);
        let model_tip = match (chosen, claude_info::problem(cx)) {
            (Some(m), _) => format!("{}: {}\n{}", m.display_name, m.resolved, m.description),
            (None, Some(p)) => format!(
                "The model the chat uses. Claude Code did not list the account's models: {p}"
            ),
            (None, None) if claude_info::loading(cx) => {
                "Asking Claude Code which models this account has…".into()
            }
            _ => "The model the chat uses".into(),
        };
        let effort_choices: Vec<(String, String)> = chosen
            .map(|m| {
                std::iter::once(("default".to_owned(), "Default effort".to_owned()))
                    .chain(m.effort_levels.iter().map(|l| {
                        let mut c = l.chars();
                        let title = c
                            .next()
                            .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                            .unwrap_or_default();
                        (l.clone(), format!("{title} effort"))
                    }))
                    .collect()
            })
            .unwrap_or_default();
        div().flex_none().px(px(10.)).pt(px(6.)).pb(px(10.)).child(
            div()
                .border_1()
                .border_color(theme::input_border())
                .rounded(px(6.))
                .bg(theme::input_bg())
                .child(Textarea::new(&self.input).appearance(false))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(2.))
                        .px(px(6.))
                        .pb(px(6.))
                        .child(picker(
                            "chat-model",
                            "chat.claude.model",
                            model_choices,
                            model_tip,
                            cx,
                        ))
                        .when(!effort_choices.is_empty(), |d| {
                            d.child(picker(
                                "chat-effort",
                                "chat.claude.effort",
                                effort_choices,
                                "How hard Claude thinks before answering".into(),
                                cx,
                            ))
                        })
                        .child(picker(
                            "chat-mode",
                            "chat.claude.permissionMode",
                            MODES
                                .iter()
                                .map(|(v, t)| (v.to_string(), t.to_string()))
                                .collect(),
                            "What Claude may do without asking".into(),
                            cx,
                        ))
                        .child(div().flex_1())
                        .child(if busy {
                            crate::workbench::parts::action_button("chat-stop", icons::DEBUG_STOP)
                                .tooltip(|w, cx| Tooltip::new("Stop").build(w, cx))
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.session.update(cx, |s, _| s.interrupt())
                                }))
                        } else {
                            crate::workbench::parts::action_button("chat-send", icons::SEND)
                                .tooltip(|w, cx| Tooltip::new("Send (Enter)").build(w, cx))
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.send(window, cx)
                                }))
                        }),
                ),
        )
    }
}

const MODES: &[(&str, &str)] = &[
    ("ask", "Ask"),
    ("acceptEdits", "Accept Edits"),
    ("auto", "Auto"),
    ("plan", "Plan"),
];

fn notice(error: bool, text: &str) -> AnyElement {
    div()
        .flex()
        .items_start()
        .gap(px(6.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(4.))
        .text_size(px(12.))
        .bg(if error {
            rgba(0xf8514914)
        } else {
            rgba(0xffffff08)
        })
        .when(error, |d| d.text_color(rgb(0xf48771)))
        .child(
            icon(if error { icons::ERROR } else { icons::INFO }, px(14.)).text_color(if error {
                rgb(0xf48771)
            } else {
                muted()
            }),
        )
        .child(div().flex_1().min_w_0().child(text.to_owned()))
        .into_any_element()
}

impl Render for ChatView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (items, busy, model, servers) = {
            let s = self.session.read(cx);
            (
                s.transcript.items.clone(),
                s.busy,
                s.transcript.model.clone(),
                s.transcript.mcp_servers.clone(),
            )
        };
        // New items follow the end of the chat, unless the user scrolled up.
        if items.len() != self.seen {
            let near_end = {
                let max = f32::from(self.scroll.max_offset().y);
                let at = -f32::from(self.scroll.offset().y);
                max - at < 40.
            };
            if near_end || self.seen == 0 {
                self.scroll.scroll_to_bottom();
            }
            self.seen = items.len();
        } else if busy {
            let max = f32::from(self.scroll.max_offset().y);
            if max + f32::from(self.scroll.offset().y) < 60. {
                self.scroll.scroll_to_bottom();
            }
        }
        let streaming = matches!(
            items.last(),
            Some(ChatItem::Text { .. } | ChatItem::Thinking { .. })
        );
        let meter = usage::context_meter(cx);
        let header = (model.is_some() || !servers.is_empty() || meter.is_some()).then(|| {
            let failed = servers.iter().filter(|s| s.1 != "connected").count();
            let tip = servers
                .iter()
                .map(|s| format!("{}: {}", s.0, s.1))
                .collect::<Vec<_>>()
                .join("\n");
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .px(px(14.))
                .py(px(4.))
                .text_size(px(11.5))
                .text_color(muted())
                .when_some(model, |d, m| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon(icons::SPARKLE, px(13.)).text_color(muted()))
                            .child(m),
                    )
                })
                .when(!servers.is_empty(), |d| {
                    d.child(
                        div()
                            .id("chat-mcp")
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .when(failed > 0, |d| d.text_color(rgb(0xcca700)))
                            .child(icon(icons::PLUG, px(13.)).text_color(muted()))
                            .child(format!("{}/{} MCP", servers.len() - failed, servers.len()))
                            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                    )
                })
                .child(div().flex_1())
                .children(meter)
        });
        let mut list: Vec<AnyElement> = Vec::new();
        if items.is_empty() {
            list.push(welcome());
        }
        for (i, item) in items.iter().enumerate() {
            if repeats_next_error(item, items.get(i + 1)) {
                continue;
            }
            if let Some(el) = self.render_item(item, cx) {
                list.push(el);
            }
        }
        if busy && !streaming {
            list.push(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(muted())
                    .child(icon(icons::LOADING, px(14.)).text_color(muted()))
                    .child("Working…")
                    .into_any_element(),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .text_size(px(13.))
            .children(header)
            .child(
                div()
                    .id("chat-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .px(px(14.))
                    .pt(px(8.))
                    .pb(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .children(list.into_iter().map(|el| div().flex_shrink_0().child(el))),
            )
            .child(self.render_input(busy, cx))
    }
}

/// Claude's text that only says what the error after it says (a failed sign-in): shown once, as the error.
fn repeats_next_error(item: &ChatItem, next: Option<&ChatItem>) -> bool {
    matches!(
        (item, next),
        (ChatItem::Text { text, .. }, Some(ChatItem::Result { is_error: true, text: Some(error), .. }))
            if text.trim() == error.trim()
    )
}

fn welcome() -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .py(px(24.))
        .text_color(muted())
        .child(icon(icons::SPARKLE, px(36.)).text_color(rgb(0xd97757)))
        .child(div().text_size(px(16.)).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(theme::foreground()).child("Ask Claude"))
        .child(div().text_center().line_height(px(19.)).child(
            "Claude works in the open folder: it reads and edits files and runs commands. Edits and commands ask for your \
             approval first.",
        ))
        .child(
            div()
                .text_center()
                .text_size(px(12.))
                .child("Uses Claude Code with your own sign-in (claude auth login). Shift+Enter starts a new line."),
        )
        .into_any_element()
}

/// The chat's view, made once.
fn render_view(window: &mut Window, cx: &mut App) -> AnyElement {
    session(cx);
    let view = match cx.global::<Chat>().view.clone() {
        Some(v) => v,
        None => {
            let v = cx.new(|cx| ChatView::new(window, cx));
            cx.global_mut::<Chat>().view = Some(v.clone());
            v
        }
    };
    view.into_any_element()
}

fn register_settings(cx: &mut App) {
    let s = |key, kind, default, description| Setting::new(key, kind, default, description);
    configuration::register(
        cx,
        Section {
            id: "chat",
            title: "Chat",
            order: 45,
            settings: vec![
                s(
                    "chat.claude.account",
                    Kind::String,
                    json!("subscription"),
                    "Which account the chat uses: \"subscription\" (Claude Code's own sign-in), \"claude:<id>\" (a Claude account added in Accounts, each with its own sign-in) or \"apiKey\" (the Anthropic API key, billed per token). Pick and manage them in Accounts.",
                )
                .order(1)
                .common(),
                s(
                    "chat.claude.model",
                    Kind::String,
                    json!("default"),
                    "The model the chat uses: one Claude Code offers (opus, sonnet, haiku) or a full model name. default is Claude Code's own choice for your account.",
                )
                .order(2),
                s(
                    "chat.claude.effort",
                    Kind::Enum(vec![("default", None), ("low", None), ("medium", None), ("high", None), ("xhigh", None), ("max", None)]),
                    json!("default"),
                    "How hard Claude thinks before answering: higher is more thorough and slower.",
                )
                .order(3),
                s(
                    "chat.claude.permissionMode",
                    Kind::Enum(vec![
                        ("ask", Some("Ask before editing files or running commands.")),
                        ("acceptEdits", Some("Edit files without asking; still ask before running commands.")),
                        ("auto", Some("Claude Code decides which actions are safe to run without asking.")),
                        ("plan", Some("Only read and plan; change nothing.")),
                    ]),
                    json!("ask"),
                    "What Claude may do without asking.",
                )
                .order(4),
                s(
                    "chat.claude.path",
                    Kind::String,
                    json!(""),
                    "Path to the Claude Code executable (claude.exe). Empty finds it on PATH or where its installers put it.",
                )
                .order(5),
                s(
                    "chat.disabledMcpServers",
                    Kind::Json,
                    json!([]),
                    "MCP servers kept out of the chat, by name: their tools are not sent, which saves tokens. Code Designer Studio's own (studio) is not started at all.",
                )
                .order(6),
            ],
        },
    );
}

/// What Claude Code offers for this account and folder: models, agents, commands and skills.
fn capabilities(cx: &App) -> Option<serde_json::Value> {
    claude_info::answer(cx)
}

/// The running chat's own answer to `initialize`.
fn session_capabilities(cx: &App) -> Option<serde_json::Value> {
    cx.try_global::<Chat>()?
        .session
        .read(cx)
        .capabilities
        .clone()
}

pub fn activate(cx: &mut App) {
    usage::activate(cx);
    contributions::register_editor_type(cx, customizations::CUSTOMIZATIONS, |_, window, cx| {
        let view = cx.new(|cx| customizations::CustomizationsEditor::new(window, cx));
        contributions::EditorInstance::new(view)
    });
    register_settings(cx);
    ui_control::start(cx);
    contributions::register_view_container(
        cx,
        ViewContainer {
            id: CONTAINER,
            title: "Chat",
            icon: icons::COMMENT_DISCUSSION,
            location: Location::AuxiliaryBar,
            order: 0,
        },
    );
    contributions::register_view(
        cx,
        View::new("workbench.panel.chat", CONTAINER, "Chat", render_view)
            .dynamic_name(|cx| {
                cx.try_global::<Chat>()
                    .map(|c| c.session.read(cx).title.clone())
                    .filter(|t| t != "New Chat")
                    .unwrap_or_else(|| "Chat".into())
                    .into()
            })
            .action("workbench.action.chat.newChat", icons::ADD, "New Chat")
            .action(
                "workbench.action.chat.history",
                icons::HISTORY,
                "Show Chats...",
            )
            .action(
                "workbench.action.chat.usage",
                icons::DASHBOARD,
                "Token Usage",
            )
            .action(
                "workbench.action.chat.customizations",
                icons::HUBOT,
                "Agents & Skills",
            )
            .action("workbench.mcp.listServer", icons::PLUG, "MCP Servers")
            .action("workbench.action.openAccounts", icons::ACCOUNT, "Accounts"),
    );
    contributions::register_editor_type(cx, accounts::ACCOUNTS, |_, window, cx| {
        let view = cx.new(|cx| accounts::AccountsEditor::new(window, cx));
        contributions::EditorInstance::new(view)
    });
    contributions::register_editor_type(cx, mcp::MCP, |_, window, cx| {
        let view = cx.new(|cx| mcp::McpEditor::new(window, cx));
        contributions::EditorInstance::new(view)
    });
    let busy = |cx: &App| {
        cx.try_global::<Chat>()
            .is_some_and(|c| c.session.read(cx).busy)
    };
    crate::platform::activity::register_ai_source(cx, busy);
    let open_screen =
        |type_id: &'static str, title: &'static str, glyph, window: &mut Window, cx: &mut App| {
            let input = contributions::EditorInput {
                type_id,
                resource: type_id.into(),
                title: title.into(),
                icon: glyph,
                description: None,
            };
            crate::workbench::editors::open_editor(input, true, window, cx);
        };
    let entries: Vec<(Command, &[&str])> = vec![
        (
            Command::new(
                "workbench.action.openAccounts",
                "Accounts",
                move |window, cx| {
                    open_screen(accounts::ACCOUNTS, "Accounts", icons::ACCOUNT, window, cx)
                },
            )
            .category("Chat"),
            &[],
        ),
        (
            Command::new(
                "workbench.action.chat.customizations",
                "Agents & Skills",
                move |window, cx| {
                    open_screen(
                        customizations::CUSTOMIZATIONS,
                        "Agents & Skills",
                        icons::HUBOT,
                        window,
                        cx,
                    )
                },
            )
            .category("Chat"),
            &[],
        ),
        (
            Command::new(
                "workbench.mcp.listServer",
                "MCP Servers",
                move |window, cx| open_screen(mcp::MCP, "MCP Servers", icons::PLUG, window, cx),
            )
            .category("Chat"),
            &[],
        ),
        (
            Command::new("workbench.action.chat.open", "Open Chat", |window, cx| {
                let open = workbench::read(cx, |wb, _| {
                    wb.auxiliary_bar_visible && wb.auxiliary_bar_container == CONTAINER
                })
                .unwrap_or(false);
                if open {
                    workbench::update(cx, |wb, cx| {
                        wb.auxiliary_bar_visible = false;
                        wb.save_layout();
                        cx.notify();
                    });
                } else {
                    show(window, cx);
                }
            })
            .category("Chat"),
            &["ctrl+alt+i"],
        ),
        (
            Command::new("workbench.action.chat.newChat", "New Chat", |window, cx| {
                open(session::new_id(), cx);
                show(window, cx);
            })
            .category("Chat"),
            &[],
        ),
        (
            Command::new("workbench.action.chat.stop", "Stop", |_, cx| {
                session(cx).update(cx, |s, _| s.interrupt());
            })
            .category("Chat")
            .enabled(busy),
            &[],
        ),
        (
            Command::new(
                "workbench.action.chat.history",
                "Show Chats...",
                |window, cx| {
                    let current = session(cx).read(cx).id.clone();
                    let items = session::list_chats()
                        .into_iter()
                        .map(|c| QuickPickItem {
                            label: format!(
                                "{}{}",
                                if c.id == current { "● " } else { "" },
                                c.title
                            )
                            .into(),
                            keys: Some(when(c.updated).into()),
                            keywords: Vec::new(),
                            run: RunCommand::with_arg("workbench.action.chat.openChat", c.id),
                        })
                        .collect::<Vec<_>>();
                    let placeholder = if items.is_empty() {
                        "No saved chats yet"
                    } else {
                        "Select a chat"
                    };
                    quick_input::show(placeholder, items, window, cx);
                },
            )
            .category("Chat"),
            &[],
        ),
        (
            Command::with_arg(
                "workbench.action.chat.openChat",
                "Open a Saved Chat",
                |arg, window, cx| {
                    if let Some(id) = arg.filter(|id| session::is_chat_id(id)) {
                        open(id.to_string(), cx);
                        show(window, cx);
                    }
                },
            )
            .category("Chat")
            .hidden(),
            &[],
        ),
        (
            Command::new(
                "workbench.action.chat.delete",
                "Delete This Chat",
                |window, cx| {
                    let id = session(cx).read(cx).id.clone();
                    ChatSession::delete_saved(&id);
                    open(session::new_id(), cx);
                    show(window, cx);
                },
            )
            .category("Chat"),
            &[],
        ),
    ];
    for (command, keys) in entries {
        let id = command.id.clone();
        commands::register(cx, command);
        for key in keys {
            crate::platform::keybindings::register(cx, key, &id);
        }
    }
}

/// "3 min ago", as the web build's chats list.
fn when(ms: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let minutes = now.saturating_sub(ms) / 60_000;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{minutes} min ago"),
        60..1440 => format!("{} h ago", minutes / 60),
        _ => format!("{} days ago", minutes / 1440),
    }
}
