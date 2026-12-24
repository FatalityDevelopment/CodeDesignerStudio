//! The chat in an editor tab (VS Code's Chat: Open Chat in Editor): the whole editor area to work in, and beside
//! it what Claude works with, as Claude's own app shows it: recent chats, the project folder, the environment
//! (account, model, effort, permissions, MCP servers, context, emulator), the task list and the subagents. The tab
//! shows the same chat as the side bar; moving it back closes the tab.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window, component::tooltip::Tooltip,
    div, prelude::FluentBuilder, px, rgba,
};

use super::{
    ChatView, accounts,
    engine::Engine,
    look,
    look::colour,
    muted, session,
    transcript::{ChatItem, ToolStatus},
};
use crate::{
    base::icons::{self, Glyph, icon},
    platform::{
        commands, configuration,
        contributions::{EditorInput, EditorInstance},
    },
    theme, workbench,
};

/// The chat tab's type (VS Code's chat editor input).
pub const CHAT_TAB: &str = "workbench.input.chatSession";

/// How many saved chats the Chats widget lists.
const RECENT: usize = 8;

pub fn input() -> EditorInput {
    EditorInput {
        type_id: CHAT_TAB,
        resource: "chat".into(),
        title: "Chat".into(),
        icon: icons::COMMENT_DISCUSSION,
        description: None,
    }
}

/// Whether the chat is open in a tab (in any group).
pub fn is_open(cx: &App) -> bool {
    workbench::read(cx, |wb, _| {
        wb.all_editors().any(|e| e.input.type_id == CHAT_TAB)
    })
    .unwrap_or(false)
}

pub fn create(window: &mut Window, cx: &mut App) -> EditorInstance {
    let chat = cx.new(|cx| ChatView::new(true, window, cx));
    super::add_view(&chat, cx);
    let input = chat.read(cx).input.clone();
    let tab = cx.new(|cx| ChatTab::new(chat, cx));
    let mut instance = EditorInstance::new(tab);
    instance.focus = Some(Rc::new(move |window, cx| {
        input.update(cx, |s, cx| s.focus(window, cx))
    }));
    instance
}

/// How long after they were drawn the widgets' files are looked at again.
const LOOK_AGAIN: Duration = Duration::from_secs(1);

/// What the widgets show that is kept in files.
#[derive(PartialEq)]
struct FromFiles {
    chats: Vec<session::Summary>,
    branch: Option<String>,
    account: String,
}

pub struct ChatTab {
    chat: Entity<ChatView>,
    /// Widgets folded to their title.
    folded: HashSet<&'static str>,
    /// What the widgets show from files, as last read; None until then.
    read: Option<FromFiles>,
    /// The next look at the files.
    look: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ChatTab {
    fn new(chat: Entity<ChatView>, cx: &mut Context<Self>) -> Self {
        let follow = cx.observe(&chat, |_, _, cx| cx.notify());
        Self {
            chat,
            folded: HashSet::new(),
            read: None,
            look: None,
            _subscriptions: vec![follow],
        }
    }

    /// Reads what the widgets show from files again, a little after they were drawn: drawing itself (with every key
    /// typed) waits for no disk.
    fn read_files(&mut self, cx: &mut Context<Self>) {
        if self.look.is_some() {
            return;
        }
        let first = self.read.is_none();
        self.look = Some(cx.spawn(async move |this, cx| {
            if !first {
                cx.background_executor().timer(LOOK_AGAIN).await;
            }
            let asked = this.update(cx, |_, cx| {
                (
                    crate::contrib::files::folder(cx),
                    match Engine::chosen(cx) {
                        Engine::Claude => {
                            configuration::get_string(cx, "chat.claude.account").to_string()
                        }
                        other => other.id().to_owned(),
                    },
                )
            });
            let Ok((folder, account)) = asked else {
                return;
            };
            let read = cx
                .background_executor()
                .spawn(async move {
                    let mut chats = session::list_chats();
                    chats.truncate(RECENT);
                    FromFiles {
                        chats,
                        branch: folder.as_deref().and_then(git_branch),
                        account: account_name(&account),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.look = None;
                if this.read.as_ref() != Some(&read) {
                    this.read = Some(read);
                    cx.notify();
                }
            });
        }));
    }

    /// A widget: its title (a click folds it), what it shows, and buttons on its title.
    fn widget(
        &self,
        key: &'static str,
        title: &str,
        badge: Option<String>,
        buttons: Vec<AnyElement>,
        body: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folded = self.folded.contains(key);
        div()
            .flex()
            .flex_col()
            .border_b_1()
            .border_color(theme::side_bar_border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(26.))
                    .pr(px(6.))
                    .child(
                        div()
                            .id(SharedString::from(format!("chat-widget-{key}")))
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .items_center()
                            .gap(px(2.))
                            .pl(px(4.))
                            .cursor_pointer()
                            .child(
                                icon(
                                    if folded {
                                        icons::CHEVRON_RIGHT
                                    } else {
                                        icons::CHEVRON_DOWN
                                    },
                                    px(16.),
                                )
                                .text_color(theme::foreground()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(gpui_kit::FontWeight::BOLD)
                                    .child(title.to_uppercase()),
                            )
                            .when_some(badge, |d, b| {
                                d.child(
                                    div()
                                        .ml(px(6.))
                                        .font_family(theme::MONO_FONT)
                                        .text_size(px(11.))
                                        .text_color(colour::address())
                                        .child(b),
                                )
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                if !this.folded.remove(key) {
                                    this.folded.insert(key);
                                }
                                cx.notify();
                            })),
                    )
                    .children(buttons),
            )
            .when(!folded, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_col()
                        .px(px(8.))
                        .pb(px(8.))
                        .gap(px(1.))
                        .text_size(px(12.))
                        .children(body),
                )
            })
            .into_any_element()
    }
}

/// A line of a widget: a glyph, a name and its value; a click runs `command` when there is one.
fn row(
    id: String,
    glyph: Glyph,
    name: &str,
    value: impl Into<SharedString>,
    command: Option<&'static str>,
) -> AnyElement {
    let value = value.into();
    let tip = value.clone();
    div()
        .id(SharedString::from(id))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(4.))
        .py(px(2.))
        .rounded(px(3.))
        .child(icon(glyph, px(14.)).text_color(muted()))
        .child(div().flex_none().text_color(muted()).child(name.to_owned()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_right()
                .child(value),
        )
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .when_some(command, |d, command| {
            d.cursor_pointer()
                .hover(|s| s.bg(theme::list_hover()))
                .on_click(move |_, window, cx| commands::execute(command, window, cx))
        })
        .into_any_element()
}

fn title_button(
    id: &'static str,
    glyph: Glyph,
    tip: &'static str,
    command: &'static str,
) -> AnyElement {
    crate::workbench::parts::action_button(id, glyph)
        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
        .on_click(move |_, window, cx| commands::execute(command, window, cx))
        .into_any_element()
}

/// The branch checked out where `folder` is (its repository's HEAD, a worktree's too); None outside a repository
/// or with a detached HEAD.
pub fn git_branch(folder: &Path) -> Option<String> {
    let mut at = Some(folder);
    while let Some(dir) = at {
        let git = dir.join(".git");
        let head = if git.is_dir() {
            Some(git.join("HEAD"))
        } else if git.is_file() {
            // A worktree: `.git` says where its own git folder is.
            std::fs::read_to_string(&git).ok().and_then(|t| {
                let to = PathBuf::from(t.trim().strip_prefix("gitdir:")?.trim());
                Some(if to.is_absolute() { to } else { dir.join(to) }.join("HEAD"))
            })
        } else {
            None
        };
        if let Some(head) = head {
            let text = std::fs::read_to_string(head).ok()?;
            return text
                .trim()
                .strip_prefix("ref: refs/heads/")
                .map(str::to_owned);
        }
        at = dir.parent();
    }
    None
}

/// The account the chat signs in with, as Accounts names it.
fn account_name(chosen: &str) -> String {
    match Engine::of_account(chosen) {
        Engine::ChatGpt => return "ChatGPT (Codex's sign-in)".into(),
        Engine::Gemini => return "Gemini".into(),
        Engine::Claude => {}
    }
    if chosen == "apiKey" {
        return "Anthropic API key".into();
    }
    if let Some(id) = chosen.strip_prefix("claude:")
        && let Some(a) = accounts::added_accounts().into_iter().find(|a| a.id == id)
    {
        return a.label;
    }
    "Claude subscription".into()
}

impl Focusable for ChatTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.chat.read(cx).focus_handle(cx)
    }
}

impl Render for ChatTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (session_entity, agent_open) = {
            let v = self.chat.read(cx);
            (v.session.clone(), v.agent.clone())
        };
        self.read_files(cx);
        let (current, model, servers, busy, session_id) = {
            let s = session_entity.read(cx);
            (
                s.id.clone(),
                s.transcript.model.clone(),
                s.transcript.mcp_servers.clone(),
                s.busy,
                s.transcript.session_id.clone(),
            )
        };
        let mut widgets: Vec<AnyElement> = Vec::new();

        // Chats: a new one, the recent ones, all of them.
        let saved = self.read.as_ref().map(|r| r.chats.clone());
        let none = saved.as_ref().is_some_and(Vec::is_empty);
        let mut chats: Vec<AnyElement> = saved
            .into_iter()
            .flatten()
            .map(|c| {
                let here = c.id == current;
                let id = c.id.clone();
                div()
                    .id(SharedString::from(format!("chat-recent-{}", c.id)))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(4.))
                    .py(px(2.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .when(here, |d| d.bg(theme::list_inactive_selection()))
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(icon(icons::COMMENT, px(14.)).text_color(if here {
                        colour::claude()
                    } else {
                        muted()
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(c.title.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(muted())
                            .child(super::when(c.updated)),
                    )
                    .on_click(move |_, _, cx| {
                        if !here {
                            super::open(id.clone(), cx);
                        }
                    })
                    .into_any_element()
            })
            .collect();
        if none {
            chats.push(
                div()
                    .px(px(4.))
                    .text_color(muted())
                    .child("No saved chats yet.")
                    .into_any_element(),
            );
        }
        chats.push(
            div()
                .id("chat-recent-all")
                .px(px(4.))
                .pt(px(4.))
                .cursor_pointer()
                .text_color(theme::text_link())
                .child("Show all chats...")
                .on_click(|_, window, cx| {
                    commands::execute("workbench.action.chat.manage", window, cx)
                })
                .into_any_element(),
        );
        widgets.push(self.widget(
            "chats",
            "Chats",
            None,
            vec![
                title_button(
                    "chat-rail-new",
                    icons::ADD,
                    "New Chat",
                    "workbench.action.chat.newChat",
                ),
                title_button(
                    "chat-rail-history",
                    icons::HISTORY,
                    "Show Chats...",
                    "workbench.action.chat.history",
                ),
            ],
            chats,
            cx,
        ));

        // Project: the folder Claude works in, and its branch.
        let folder = crate::contrib::files::folder(cx);
        let project: Vec<AnyElement> = match &folder {
            Some(path) => {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                let mut lines = vec![
                    row(
                        "chat-project-folder".into(),
                        icons::FOLDER_OPENED,
                        "Folder",
                        name,
                        None,
                    ),
                    div()
                        .px(px(4.))
                        .pb(px(2.))
                        .text_size(px(11.))
                        .text_color(muted())
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(path.display().to_string())
                        .into_any_element(),
                ];
                if let Some(branch) = self.read.as_ref().and_then(|r| r.branch.clone()) {
                    lines.push(row(
                        "chat-project-branch".into(),
                        icons::GIT_BRANCH,
                        "Branch",
                        branch,
                        None,
                    ));
                }
                lines
            }
            None => vec![
                div()
                    .px(px(4.))
                    .text_color(muted())
                    .child("No folder is open: the chat works in your home folder.")
                    .into_any_element(),
            ],
        };
        widgets.push(self.widget(
            "project",
            "Project",
            None,
            vec![title_button(
                "chat-rail-folder",
                icons::FOLDER_OPENED,
                "Open Folder...",
                "workbench.action.files.openFolder",
            )],
            project,
            cx,
        ));

        // Environment: who Claude is and what it may use.
        let setting = |key: &str| configuration::get_string(cx, key).to_string();
        let model_name = model.unwrap_or_else(|| setting(Engine::chosen(cx).model_key()));
        let failed = servers.iter().filter(|s| s.1 != "connected").count();
        let mcp = if servers.is_empty() {
            "starts with the next message".to_owned()
        } else if failed == 0 {
            format!("{} connected", servers.len())
        } else {
            format!("{}/{} connected", servers.len() - failed, servers.len())
        };
        let emulator = crate::contrib::console::summary(cx);
        let emulator = emulator
            .lines()
            .next()
            .unwrap_or_default()
            .trim_start_matches("emulator: ")
            .to_owned();
        let mut environment = vec![
            row(
                "chat-env-account".into(),
                icons::ACCOUNT,
                "Account",
                self.read
                    .as_ref()
                    .map(|r| r.account.clone())
                    .unwrap_or_default(),
                Some("workbench.action.openAccounts"),
            ),
            row(
                "chat-env-model".into(),
                icons::SPARKLE,
                "Model",
                model_name,
                None,
            ),
            row(
                "chat-env-effort".into(),
                icons::LIGHTBULB,
                "Effort",
                Engine::chosen(cx)
                    .effort_key()
                    .map(setting)
                    .unwrap_or_else(|| "its own".into()),
                None,
            ),
            row(
                "chat-env-mode".into(),
                icons::KEY,
                "Permissions",
                setting("chat.claude.permissionMode"),
                None,
            ),
            row(
                "chat-env-mcp".into(),
                icons::PLUG,
                "MCP",
                mcp,
                Some("workbench.mcp.listServer"),
            ),
            row(
                "chat-env-emulator".into(),
                icons::GAME,
                "Emulator",
                emulator,
                None,
            ),
        ];
        if let Some(meter) = super::usage::context_meter(cx) {
            environment.push(
                div()
                    .id("chat-env-context")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(4.))
                    .py(px(2.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(icon(icons::DASHBOARD, px(14.)).text_color(muted()))
                    .child(div().text_color(muted()).child("Context"))
                    .child(div().flex_1())
                    .child(meter)
                    .on_click(|_, window, cx| {
                        commands::execute("workbench.action.chat.usage", window, cx)
                    })
                    .into_any_element(),
            );
        }
        if let Some(id) = session_id {
            environment.push(row(
                "chat-env-session".into(),
                icons::TERMINAL,
                "Session",
                id.chars().take(8).collect::<String>(),
                None,
            ));
        }
        widgets.push(self.widget(
            "environment",
            "Environment",
            None,
            vec![title_button(
                "chat-rail-settings",
                icons::SETTINGS_GEAR,
                "Agents & Skills",
                "workbench.action.chat.customizations",
            )],
            environment,
            cx,
        ));

        // Tasks: the chat's own task list (Claude's last TodoWrite).
        let items = &session_entity.read(cx).transcript.items;
        let todos = items
            .iter()
            .rev()
            .find_map(|i| match i {
                ChatItem::Tool {
                    name,
                    input,
                    parent: None,
                    ..
                } if name == "TodoWrite" => Some(look::todos(input)),
                _ => None,
            })
            .unwrap_or_default();
        if !todos.is_empty() {
            let done = todos.iter().filter(|t| t.1 == "completed").count();
            let all = todos.len();
            let body = todos
                .into_iter()
                .map(|(text, status)| {
                    let glyph: AnyElement = match status.as_str() {
                        "completed" => icon(icons::CHECK, px(13.))
                            .text_color(colour::done())
                            .into_any_element(),
                        "in_progress" => icon(icons::ARROW_RIGHT, px(13.))
                            .text_color(colour::current())
                            .into_any_element(),
                        _ => div()
                            .w(px(13.))
                            .text_color(muted())
                            .child("○")
                            .into_any_element(),
                    };
                    div()
                        .flex()
                        .items_start()
                        .gap(px(6.))
                        .px(px(4.))
                        .py(px(1.))
                        .child(div().pt(px(2.)).child(glyph))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .when(status == "completed", |d| {
                                    d.text_color(muted()).line_through()
                                })
                                .when(status == "in_progress", |d| {
                                    d.text_color(colour::target())
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                })
                                .child(text),
                        )
                        .into_any_element()
                })
                .collect();
            widgets.push(self.widget(
                "tasks",
                "Tasks",
                Some(format!("{done}/{all}")),
                Vec::new(),
                body,
                cx,
            ));
        }

        // Agents: the chat's subagents; a click opens one's own conversation.
        let items = &session_entity.read(cx).transcript.items;
        let agents: Vec<(String, String, ToolStatus)> = items
            .iter()
            .filter_map(|i| match i {
                ChatItem::Tool {
                    id,
                    name,
                    input,
                    status,
                    ..
                } if session::is_agent_tool(name) => {
                    Some((id.clone(), session::agent_label(input), *status))
                }
                _ => None,
            })
            .collect();
        if !agents.is_empty() {
            let running = agents.iter().filter(|a| a.2 == ToolStatus::Running).count();
            let chat = self.chat.clone();
            let body = agents
                .into_iter()
                .rev()
                .map(|(id, label, status)| {
                    let open = agent_open.as_deref() == Some(id.as_str());
                    let chat = chat.clone();
                    let target = id.clone();
                    div()
                        .id(SharedString::from(format!("chat-rail-agent-{id}")))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(4.))
                        .py(px(2.))
                        .rounded(px(3.))
                        .cursor_pointer()
                        .when(open, |d| d.bg(theme::list_inactive_selection()))
                        .hover(|s| s.bg(theme::list_hover()))
                        .child(icon(icons::HUBOT, px(14.)).text_color(colour::label()))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(label),
                        )
                        .child(super::status_mark(status))
                        .on_click(move |_, _, cx| {
                            let target = target.clone();
                            chat.update(cx, |v, cx| v.show_agent(Some(target), cx));
                        })
                        .into_any_element()
                })
                .collect();
            widgets.push(self.widget(
                "agents",
                "Agents",
                Some(if running > 0 {
                    format!("{running} running")
                } else {
                    String::new()
                }),
                Vec::new(),
                body,
                cx,
            ));
        }

        let rail = div()
            .id("chat-rail")
            .flex_none()
            .w(px(280.))
            .h_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .bg(theme::side_bar_bg())
            .border_l_1()
            .border_color(theme::side_bar_border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(35.))
                    .px(px(12.))
                    .gap(px(6.))
                    .child(icon(icons::SPARKLE, px(14.)).text_color(if busy {
                        colour::claude()
                    } else {
                        muted()
                    }))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.))
                            .text_color(muted())
                            .child(if busy { "CLAUDE IS WORKING" } else { "SESSION" }),
                    )
                    .child(title_button(
                        "chat-rail-sidebar",
                        icons::SCREEN_NORMAL,
                        "Move Chat to the Side Bar",
                        "workbench.action.chat.openInSidebar",
                    )),
            )
            .children(widgets);
        div()
            .size_full()
            .flex()
            .bg(theme::editor_bg())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .bg(rgba(0x00000000))
                    .child(self.chat.clone()),
            )
            .child(rail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_branch_of_a_repository_and_of_a_worktree() {
        let root = std::env::temp_dir().join(format!("cds-branch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let repo = root.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src/deep")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/native-workbench\n").unwrap();
        assert_eq!(
            git_branch(&repo.join("src/deep")).as_deref(),
            Some("native-workbench")
        );
        // A worktree's `.git` file points at its own git folder.
        let wt_git = repo.join(".git/worktrees/wt");
        std::fs::create_dir_all(&wt_git).unwrap();
        std::fs::write(wt_git.join("HEAD"), "ref: refs/heads/feature\n").unwrap();
        let wt = root.join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", wt_git.display())).unwrap();
        assert_eq!(git_branch(&wt).as_deref(), Some("feature"));
        // A detached HEAD has no branch.
        std::fs::write(repo.join(".git/HEAD"), "0123456789abcdef\n").unwrap();
        assert_eq!(git_branch(&repo), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
