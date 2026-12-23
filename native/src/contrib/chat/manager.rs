//! The Chats page: every saved chat in a list like the Disassembly's (Code Designer's toolbar, search bar and rows),
//! with what each held (messages, tool calls, agents, pictures, cost) and what can be done with it: open, rename,
//! export as Markdown, delete.

use std::collections::HashSet;

use gpui_kit::{
    App, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    Subscription, Window,
    component::{
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px,
};
use serde_json::Value;

use super::{look::colour, session};
use crate::{
    base::icons::{self, icon},
    platform::contributions::{EditorInput, EditorInstance},
    theme,
};

pub const CHATS_PAGE: &str = "workbench.editor.chats";

pub fn input() -> EditorInput {
    EditorInput {
        type_id: CHATS_PAGE,
        resource: "chats".into(),
        title: "Chats".into(),
        icon: icons::COMMENT_DISCUSSION,
        description: None,
    }
}

pub fn create(window: &mut Window, cx: &mut App) -> EditorInstance {
    let view = cx.new(|cx| ChatsPage::new(window, cx));
    EditorInstance::new(view)
}

/// A saved chat, read whole for the page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub created: u64,
    pub updated: u64,
    /// The first thing the user asked.
    pub first: String,
    pub messages: usize,
    pub tools: usize,
    pub agents: usize,
    pub pictures: usize,
    pub cost: f64,
    pub tokens: u64,
}

/// What a saved chat file holds, for the page.
pub fn entry(v: &Value) -> Option<Entry> {
    let items = v.get("items").and_then(Value::as_array)?;
    let kind = |i: &Value| {
        i.get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let mut e = Entry {
        id: v.get("id")?.as_str()?.to_owned(),
        title: v
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Chat")
            .to_owned(),
        created: v.get("created").and_then(Value::as_u64).unwrap_or(0),
        updated: v.get("updated").and_then(Value::as_u64).unwrap_or(0),
        pictures: v
            .get("images")
            .and_then(Value::as_object)
            .map(|m| m.values().filter_map(Value::as_array).map(Vec::len).sum())
            .unwrap_or(0),
        ..Default::default()
    };
    for i in items {
        match kind(i).as_str() {
            "user" => {
                e.messages += 1;
                if e.first.is_empty() {
                    e.first = i
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                }
            }
            "tool" => {
                let name = i.get("name").and_then(Value::as_str).unwrap_or_default();
                if session::is_agent_tool(name) {
                    e.agents += 1;
                } else {
                    e.tools += 1;
                }
            }
            "result" => {
                e.cost += i.get("costUsd").and_then(Value::as_f64).unwrap_or(0.);
                e.tokens += ["inputTokens", "outputTokens"]
                    .iter()
                    .filter_map(|k| i.get(*k).and_then(Value::as_u64))
                    .sum::<u64>();
            }
            _ => {}
        }
    }
    Some(e)
}

pub fn entries() -> Vec<Entry> {
    let mut out: Vec<Entry> = std::fs::read_dir(session::chats_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            entry(&serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?)
        })
        .collect();
    out.sort_by_key(|c| std::cmp::Reverse(c.updated));
    out
}

/// A saved chat as Markdown: the user's messages, Claude's answers, and one line per tool call.
pub fn markdown(v: &Value) -> String {
    let mut out = format!(
        "# {}\n\n",
        v.get("title").and_then(Value::as_str).unwrap_or("Chat")
    );
    let s = |i: &Value, k: &str| {
        i.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    for i in v
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if i.get("parent").is_some_and(|p| !p.is_null()) {
            continue;
        }
        match s(i, "kind").as_str() {
            "user" => out.push_str(&format!("**You:** {}\n\n", s(i, "text"))),
            "text" => out.push_str(&format!("{}\n\n", s(i, "text"))),
            "tool" => {
                let name = s(i, "name");
                let d =
                    super::display::describe_tool(&name, i.get("input").unwrap_or(&Value::Null));
                out.push_str(&format!(
                    "> `{}`{}\n\n",
                    d.verb,
                    d.target.map(|t| format!(" {t}")).unwrap_or_default()
                ));
            }
            _ => {}
        }
    }
    out
}

fn file(id: &str) -> std::path::PathBuf {
    session::chats_dir().join(format!("{id}.json"))
}

fn read(id: &str) -> Option<Value> {
    serde_json::from_str(&std::fs::read_to_string(file(id)).ok()?).ok()
}

/// "today 14:05", "3 days ago".
fn when(ms: u64) -> String {
    super::when(ms)
}

pub struct ChatsPage {
    focus: FocusHandle,
    search: Entity<InputState>,
    entries: Vec<Entry>,
    /// Chats whose Delete was clicked once: the next click deletes.
    confirming: HashSet<String>,
    _subscriptions: Vec<Subscription>,
}

impl ChatsPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats"));
        let changed = cx.subscribe(&search, |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            focus: cx.focus_handle(),
            search,
            entries: entries(),
            confirming: HashSet::new(),
            _subscriptions: vec![changed],
        }
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        self.entries = entries();
        cx.notify();
    }

    fn open(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        super::open(id.to_owned(), cx);
        super::show(window, cx);
    }

    fn rename(&mut self, e: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        let id = e.id.clone();
        let page = cx.entity().downgrade();
        crate::workbench::quick_input::prompt_with(
            "New name for the chat",
            e.title.clone(),
            move |name, _, cx| {
                let name = name.trim().to_owned();
                if name.is_empty() {
                    return;
                }
                super::rename(&id, &name, cx);
                let _ = page.update(cx, |p, cx| p.reload(cx));
            },
            window,
            cx,
        );
    }

    fn export(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = read(id) {
            crate::platform::commands::execute_with(
                "workbench.action.files.newUntitledFile",
                Some(markdown(&v).into()),
                window,
                cx,
            );
        }
    }

    fn delete(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.confirming.remove(id) {
            self.confirming.insert(id.to_owned());
            cx.notify();
            return;
        }
        super::delete(id, cx);
        self.reload(cx);
    }
}

impl Focusable for ChatsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// A small text button in the Disassembly toolbar's style (`.cd-tool`).
fn tool(
    id: impl Into<SharedString>,
    label: &'static str,
    danger: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(gpui_kit::ElementId::Name(id.into()))
        .px(px(8.))
        .h(px(22.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(colour::border())
        .text_size(px(11.5))
        .cursor_pointer()
        .text_color(if danger {
            colour::error()
        } else {
            theme::foreground()
        })
        .bg(gpui_kit::rgba(0xffffff0d))
        .hover(|s| s.bg(gpui_kit::rgba(0xffffff1f)))
        .child(label)
}

fn stat(glyph: crate::base::icons::Glyph, n: String, tip: &'static str) -> impl IntoElement {
    div()
        .id(SharedString::from(format!("stat-{tip}-{n}")))
        .flex()
        .items_center()
        .gap(px(3.))
        .child(icon(glyph, px(12.)).text_color(theme::description_foreground()))
        .child(n)
        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
}

impl Render for ChatsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_lowercase();
        let current = super::session(cx).read(cx).id.clone();
        let shown: Vec<Entry> = self
            .entries
            .iter()
            .filter(|e| {
                query.is_empty()
                    || e.title.to_lowercase().contains(&query)
                    || e.first.to_lowercase().contains(&query)
            })
            .cloned()
            .collect();
        let total_cost: f64 = self.entries.iter().fold(0., |sum, e| sum + e.cost);
        let summary = format!(
            "{} chats · {} shown · ${total_cost:.2} in all",
            self.entries.len(),
            shown.len()
        );
        let rows = shown.into_iter().map(|e| {
            let open_id = e.id.clone();
            let (rename_e, export_id, delete_id) = (e.clone(), e.id.clone(), e.id.clone());
            let confirming = self.confirming.contains(&e.id);
            let is_current = e.id == current;
            div()
                .id(SharedString::from(format!("chat-row-{}", e.id)))
                .group("chat-row")
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .py(px(8.))
                .border_b_1()
                .border_color(colour::border())
                .cursor_pointer()
                .hover(|s| s.bg(gpui_kit::rgba(0xffffff0d)))
                .when(is_current, |d| {
                    d.bg(colour::running_bg())
                        .border_l_2()
                        .border_color(colour::current())
                })
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open(&open_id, window, cx)
                }))
                .child(
                    icon(icons::COMMENT_DISCUSSION, px(16.)).text_color(if is_current {
                        colour::current()
                    } else {
                        colour::label()
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(px(13.))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(e.title.clone()),
                                )
                                .when(is_current, |d| {
                                    d.child(
                                        div()
                                            .px(px(5.))
                                            .rounded(px(3.))
                                            .text_size(px(10.))
                                            .bg(gpui_kit::rgba(0xf0c04026))
                                            .text_color(colour::current())
                                            .child("OPEN"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(12.))
                                .text_color(theme::description_foreground())
                                .child(e.first.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .flex_none()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(11.5))
                        .text_color(theme::description_foreground())
                        .child(stat(
                            icons::ACCOUNT,
                            e.messages.to_string(),
                            "Your messages",
                        ))
                        .child(stat(icons::TOOLS, e.tools.to_string(), "Tool calls"))
                        .when(e.agents > 0, |d| {
                            d.child(stat(icons::HUBOT, e.agents.to_string(), "Agents"))
                        })
                        .when(e.pictures > 0, |d| {
                            d.child(stat(
                                icons::DEVICE_CAMERA,
                                e.pictures.to_string(),
                                "Pictures",
                            ))
                        })
                        .when(e.cost > 0., |d| {
                            d.child(
                                div()
                                    .text_color(colour::target())
                                    .child(format!("${:.2}", e.cost)),
                            )
                        })
                        .child(
                            div()
                                .w(px(120.))
                                .text_color(colour::address())
                                .child(when(e.updated)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .flex_none()
                        .invisible()
                        .group_hover("chat-row", |s| s.visible())
                        .when(confirming, |d| d.visible())
                        .child(tool(format!("rename-{}", e.id), "Rename", false).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.rename(&rename_e, window, cx)
                            }),
                        ))
                        .child(tool(format!("export-{}", e.id), "Export", false).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.export(&export_id, window, cx)
                            }),
                        ))
                        .child(
                            tool(
                                format!("delete-{}", e.id),
                                if confirming { "Delete?" } else { "Delete" },
                                true,
                            )
                            .when(confirming, |d| d.bg(gpui_kit::rgba(0xf4877133)))
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.delete(&delete_id, cx)
                                },
                            )),
                        ),
                )
        });
        div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::editor_bg())
            .font_family(theme::UI_FONT)
            .text_size(px(13.))
            .child(
                // The toolbar (`.cd-toolbar`).
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .px(px(14.))
                    .py(px(6.))
                    .bg(colour::toolbar())
                    .border_b_1()
                    .border_color(colour::border())
                    .child(icon(icons::COMMENT_DISCUSSION, px(16.)).text_color(colour::claude()))
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("Chats"),
                    )
                    .child(
                        div()
                            .w(px(280.))
                            .child(Input::new(&self.search).cleanable(true)),
                    )
                    .child(
                        tool("chats-new", "New Chat", false).on_click(|_, window, cx| {
                            crate::platform::commands::execute(
                                "workbench.action.chat.newChat",
                                window,
                                cx,
                            )
                        }),
                    )
                    .child(
                        tool("chats-refresh", "Refresh", false)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reload(cx))),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(11.))
                            .text_color(theme::description_foreground())
                            .child(summary),
                    ),
            )
            .child(
                div()
                    .id("chats-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows)
                    .when(self.entries.is_empty(), |d| {
                        d.child(
                            div()
                                .p(px(24.))
                                .text_color(theme::description_foreground())
                                .child(
                                    "No saved chats yet: a chat is saved after its first answer.",
                                ),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn saved() -> Value {
        json!({
            "id": "c1", "title": "Find the pad", "created": 1, "updated": 2,
            "images": { "user-1": ["a.png", "b.png"] },
            "items": [
                {"kind":"user","id":"user-1","text":"Where is the   pad word?"},
                {"kind":"text","id":"t1","text":"Let me look."},
                {"kind":"tool","id":"tu1","name":"mcp__ps2__read_memory","input":{"address":4096},"status":"done"},
                {"kind":"tool","id":"tu2","name":"Task","input":{"description":"Search"},"status":"done"},
                {"kind":"tool","id":"tu3","name":"Read","input":{"file_path":"a.rs"},"status":"done","parent":"tu2"},
                {"kind":"result","id":"r1","costUsd":0.25,"inputTokens":100,"outputTokens":20},
                {"kind":"user","id":"user-2","text":"Thanks"}
            ]
        })
    }

    #[test]
    fn counts_what_a_chat_holds() {
        let e = entry(&saved()).unwrap();
        assert_eq!(e.first, "Where is the pad word?");
        assert_eq!((e.messages, e.tools, e.agents, e.pictures), (2, 2, 1, 2));
        assert_eq!(e.tokens, 120);
        assert!((e.cost - 0.25).abs() < 1e-9);
    }

    #[test]
    fn exports_the_main_conversation_as_markdown() {
        let md = markdown(&saved());
        assert!(md.starts_with("# Find the pad\n\n**You:** Where is the   pad word?"));
        assert!(md.contains("Let me look."));
        // The agent's own calls stay with the agent.
        assert!(!md.contains("a.rs"));
    }
}
