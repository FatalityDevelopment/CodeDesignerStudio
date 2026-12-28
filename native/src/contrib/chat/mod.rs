//! The chat (`web/src/contrib/chat`): Claude, in the secondary side bar as VS Code's chat. Claude Code runs in the
//! open folder with the user's own login; its replies stream in as Markdown, tool calls show as cards with their
//! input and result, approvals it asks for are answered in the chat (Allow, Always Allow, Deny; questions and plans
//! get their own cards), and the input picks the model, effort and what Claude may do without asking.

mod accounts;
mod allowed;
mod cards;
mod claude_info;
pub mod code;
mod code_actions;
mod codex;
mod customizations;
mod display;
mod edits;
pub mod engine;
mod gemini;
mod graph_card;
mod images;
mod links;
mod look;
mod manager;
mod mcp;
mod patch_card;
mod resume;
mod rows;
mod session;
mod stop_card;
mod struct_card;
pub mod studio;
mod suggest;
mod tab;
mod text;
mod transcript;
pub mod ui_control;
mod usage;
#[cfg(test)]
mod view_tests;

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, ClipboardEntry, Context, Entity, ExternalPaths,
    FocusHandle, Focusable, FollowMode, Global, ImageFormat, InteractiveElement, IntoElement,
    KeyDownEvent, ListAlignment, ListState, ObjectFit, ParentElement, PathPromptOptions, Render,
    Rgba, SharedString, StatefulInteractiveElement, Styled, StyledImage, Subscription, Task,
    WeakEntity, Window,
    component::{
        input::{InputEvent, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div, img, list,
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
use code::As;
use display::{Diff, DiffKind, describe_tool, edit_diff, permission_question};
use engine::Engine;
use look::colour;
use rows::{Kind as RowKind, Row};
use session::{ChatSession, Decision, Options};
use transcript::{Answer, ChatItem, ToolStatus};

const CONTAINER: &str = "chat";

/// The open chat and its views: the side bar's, and the chat tab's while one is open.
struct Chat {
    session: Entity<ChatSession>,
    view: Option<Entity<ChatView>>,
    tabs: Vec<WeakEntity<ChatView>>,
    /// Chats left while Claude worked in them: it goes on, and says when it is done or needs an answer.
    background: Vec<Background>,
}

struct Background {
    session: Entity<ChatSession>,
    /// What was last said of it.
    told: Told,
    _watch: Subscription,
}

#[derive(Clone, PartialEq)]
enum Told {
    Nothing,
    Asks(String),
    Done,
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
        tabs: Vec::new(),
        background: Vec::new(),
    });
    // Closed while Claude worked: what it had done so far is kept, and the chat can be continued.
    cx.on_app_quit(|cx| {
        for s in all_sessions(cx) {
            s.update(cx, |s, _| s.save());
        }
        async {}
    })
    .detach();
    session
}

/// The open chat and those working in the background.
fn all_sessions(cx: &App) -> Vec<Entity<ChatSession>> {
    cx.try_global::<Chat>()
        .map(|c| {
            std::iter::once(&c.session)
                .chain(c.background.iter().map(|b| &b.session))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// What a line under a picker's choices does.
type PickerAction = fn(&mut Window, &mut App);

/// Ends `engine`'s program in every chat that waits (it starts again with the next message); false, and none is ended,
/// while it works in one.
fn stop_idle_chats(engine: Engine, cx: &mut App) -> bool {
    let mut sessions = all_sessions(cx);
    sessions.retain(|s| s.read(cx).engine(cx) == engine);
    if sessions.iter().any(|s| s.read(cx).busy) {
        return false;
    }
    for s in sessions {
        s.update(cx, |s, _| s.stop());
    }
    true
}

/// Whether Claude is working in a chat (the open one, or one left while it worked).
fn is_working(id: &str, cx: &App) -> bool {
    all_sessions(cx).iter().any(|s| {
        let s = s.read(cx);
        s.busy && s.id == id
    })
}

/// Whether Claude is working in a chat (Discord's presence says so).
pub fn is_busy(cx: &App) -> bool {
    all_sessions(cx).iter().any(|s| s.read(cx).busy)
}

/// Leaves a chat to work in the background.
fn leave_working(session: Entity<ChatSession>, cx: &mut App) {
    let watch = cx.subscribe(&session, |session, _: &session::Changed, cx| {
        let (now, title, id) = {
            let s = session.read(cx);
            let asks = s.transcript.items.iter().rev().find_map(|i| match i {
                ChatItem::Permission {
                    id,
                    status: Answer::Pending,
                    ..
                } => Some(Told::Asks(id.clone())),
                _ => None,
            });
            let now = if s.busy {
                asks.unwrap_or(Told::Nothing)
            } else {
                Told::Done
            };
            (now, s.title.clone(), s.id.clone())
        };
        let Some(b) = cx
            .global_mut::<Chat>()
            .background
            .iter_mut()
            .find(|b| b.session == session)
        else {
            return;
        };
        if b.told == now {
            return;
        }
        b.told = now.clone();
        let name = session.read(cx).engine(cx).name();
        let text = match now {
            Told::Nothing => return,
            Told::Asks(_) => format!("{name} needs your answer in \"{title}\"."),
            Told::Done => {
                // Its process is not needed until the chat goes on; what it changed can still be undone.
                session.update(cx, |s, _| s.stop());
                format!("{name} finished in \"{title}\".")
            }
        };
        crate::platform::notifications::with_action(cx, text, "Open Chat", move |window, cx| {
            open(id.clone(), cx);
            show(window, cx);
        });
    });
    cx.global_mut::<Chat>().background.push(Background {
        session,
        told: Told::Nothing,
        _watch: watch,
    });
}

/// A chat tab's view, so it follows the chat opened (the side bar's is `Chat::view`).
fn add_view(view: &Entity<ChatView>, cx: &mut App) {
    session(cx);
    let tabs = &mut cx.global_mut::<Chat>().tabs;
    tabs.retain(|v| v.upgrade().is_some());
    tabs.push(view.downgrade());
}

/// Opens a saved chat (or a new one, for a new id). Claude goes on working in the one left.
fn open(id: String, cx: &mut App) {
    if session(cx).read(cx).id == id {
        return;
    }
    let left = cx
        .global::<Chat>()
        .background
        .iter()
        .position(|b| b.session.read(cx).id == id);
    let session = match left {
        Some(i) => cx.global_mut::<Chat>().background.remove(i).session,
        None => cx.new(|_| ChatSession::load(&id)),
    };
    open_session(session, cx);
}

fn open_session(session: Entity<ChatSession>, cx: &mut App) {
    let current = self::session(cx);
    current.update(cx, |s, _| {
        if !s.busy {
            s.stop();
        }
        s.save();
    });
    if current.read(cx).busy {
        leave_working(current, cx);
    }
    storage::set("chat.active", session.read(cx).id.as_str());
    let views: Vec<Entity<ChatView>> = {
        let c = cx.global::<Chat>();
        c.view
            .iter()
            .cloned()
            .chain(c.tabs.iter().filter_map(WeakEntity::upgrade))
            .collect()
    };
    cx.global_mut::<Chat>().session = session.clone();
    for view in views {
        view.update(cx, |v, cx| v.attach(session.clone(), cx));
    }
    cx.refresh_windows();
}

/// Shows the chat where it is: its tab while one is open, else the side bar.
fn show(window: &mut Window, cx: &mut App) {
    if tab::is_open(cx) {
        workbench::editors::open_editor(tab::input(), true, window, cx);
        return;
    }
    workbench::update(cx, |wb, cx| wb.show_auxiliary_container(CONTAINER, cx));
    if let Some(view) = cx.try_global::<Chat>().and_then(|c| c.view.clone()) {
        let input = view.read(cx).input.clone();
        input.update(cx, |s, cx| s.focus(window, cx));
    }
}

/// The side bar holds the chat (and shows it).
fn chat_in_side_bar(cx: &App) -> bool {
    workbench::read(cx, |wb, _| {
        wb.auxiliary_bar_visible && wb.auxiliary_bar_container == CONTAINER
    })
    .unwrap_or(false)
}

fn allowed_project(cx: &mut App) -> Option<PathBuf> {
    session(cx)
        .read(cx)
        .project()
        .or_else(|| crate::contrib::files::folder(cx))
}

/// What Claude may always do in the open project; picking one takes it away.
fn manage_allowed(window: &mut Window, cx: &mut App) {
    use crate::{
        platform::commands::RunCommand,
        workbench::quick_input::{self, QuickPickItem},
    };
    let Some(project) = allowed_project(cx) else {
        return crate::platform::notifications::info(cx, "Open a folder first.");
    };
    let list = allowed::list(&project);
    if list.is_empty() {
        return crate::platform::notifications::info(
            cx,
            "Nothing is always allowed in this project. Choose Always in This Project when the chat asks.",
        );
    }
    let items = list
        .into_iter()
        .map(|key| {
            // Claude shapes these: one line, not a wall of text.
            let title = allowed::title(&key).replace('\n', " ");
            QuickPickItem {
                label: title.into(),
                keys: None,
                keywords: Vec::new(),
                run: RunCommand::with_arg("workbench.action.chat.askAgain", key),
            }
        })
        .collect();
    quick_input::show(
        "Pick one for the chat to ask about again",
        items,
        window,
        cx,
    );
}

/// Whether one of the chat's extras is on: its own setting, unless Classic view turns them all off.
fn view_on(cx: &App, key: &str) -> bool {
    !configuration::get_bool(cx, "chat.view.classic") && configuration::get_bool(cx, key)
}

/// Renames a saved chat (the open one too).
fn rename(id: &str, name: &str, cx: &mut App) {
    session(cx);
    let here = all_sessions(cx).into_iter().find(|s| s.read(cx).id == id);
    if let Some(here) = here {
        here.update(cx, |s, cx| {
            s.title = name.to_owned();
            s.save();
            cx.notify();
        });
        cx.refresh_windows();
        return;
    }
    let path = session::chats_dir().join(format!("{id}.json"));
    if let Some(mut v) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        v["title"] = name.into();
        let _ = crate::base::safe_file::write(&path, v.to_string().as_bytes());
    }
}

/// Deletes a saved chat; the open one is replaced by a new chat.
fn delete(id: &str, cx: &mut App) {
    let is_open = session(cx).read(cx).id == id;
    for s in all_sessions(cx) {
        if s.read(cx).id == id {
            // Before anything saves it again.
            s.update(cx, |s, cx| {
                s.mark_deleted();
                s.stop();
                s.busy = false;
                cx.notify();
            });
        }
    }
    let ids: Vec<bool> = cx
        .global::<Chat>()
        .background
        .iter()
        .map(|b| b.session.read(cx).id != id)
        .collect();
    let mut keep = ids.into_iter();
    cx.global_mut::<Chat>()
        .background
        .retain(|_| keep.next().unwrap_or(true));
    ChatSession::delete_saved(id);
    if is_open {
        open(session::new_id(), cx);
    }
}

/// The options a message goes with: the chat's settings, in the open folder.
fn options(cx: &App) -> Options {
    let engine = Engine::chosen(cx);
    let text = |key: &str| configuration::get_string(cx, key).to_string();
    let path = text(engine.path_key());
    Options {
        engine,
        cwd: crate::contrib::files::folder(cx),
        add_dir: None,
        model: text(engine.model_key()),
        effort: engine.effort_key().map(text).unwrap_or_default(),
        permission_mode: text("chat.claude.permissionMode"),
        path: (!path.is_empty()).then(|| path.into()),
        mcp_config: app_servers(cx),
        disallowed: disabled_servers(cx)
            .into_iter()
            .filter(|n| n != "studio")
            .map(|n| format!("mcp__{n}"))
            .collect(),
        allowed: looking_tools(cx),
        auth: match engine {
            Engine::Claude => accounts::chat_auth(cx),
            _ => Ok(accounts::Auth::Subscription(None)),
        },
        account: match engine {
            Engine::Claude => text("chat.claude.account"),
            other => other.id().to_owned(),
        },
        gemini_key: match engine {
            Engine::Gemini => accounts::gemini_key(),
            _ => Ok(None),
        },
        trusted: false,
    }
}

/// The folders the user lets Gemini CLI trust, kept with the user's own state: a folder cannot say it of itself.
const GEMINI_TRUSTS: &str = "chat.gemini.trustedFolders";

fn gemini_trusts() -> Vec<String> {
    storage::get(GEMINI_TRUSTS)
        .map(|v| engine::strings(&v))
        .unwrap_or_default()
}

fn trusts_gemini(folder: &Path) -> bool {
    gemini_trusts()
        .iter()
        .any(|f| edits::same(Path::new(f), folder))
}

/// Whether Gemini CLI works in a folder without Studio's tools, because nobody said it may trust it.
fn gemini_distrusts(folder: &Path) -> bool {
    gemini::trusted(folder, &session::home()) != Some(true)
        && !(gemini::trusted(folder, &session::home()).is_none() && trusts_gemini(folder))
}

/// Asks whether Gemini CLI may trust a folder.
fn trust_for_gemini(folder: PathBuf, window: &mut Window, cx: &mut App) {
    if !gemini_distrusts(&folder) {
        return crate::platform::notifications::info(cx, "Gemini CLI trusts this folder already.");
    }
    if gemini::trusted(&folder, &session::home()) == Some(false) {
        return crate::platform::notifications::info(
            cx,
            "You told Gemini CLI not to trust this folder. Change that in Gemini CLI, with /permissions.",
        );
    }
    let answer = crate::platform::dialogs::prompt(
        window,
        cx,
        gpui_kit::PromptLevel::Warning,
        &format!("Let Gemini CLI trust {}?", folder.display()),
        Some(
            "It then starts MCP servers here, which is how it gets Studio's tools. It also follows the folder's own \
             .gemini settings and .env file, which can name programs to run: trust only a folder whose files you trust.",
        ),
        &["Trust Folder", "Cancel"],
    );
    cx.spawn(async move |_| {
        if answer.await == Ok(0) {
            let mut all = gemini_trusts();
            all.push(folder.display().to_string());
            storage::set(GEMINI_TRUSTS, json!(all));
        }
    })
    .detach();
}

/// Studio's tools that only look (its features' read tools, and the UI's looking ones): Claude uses them without
/// asking, as it reads files without asking.
fn looking_tools(cx: &App) -> Vec<String> {
    let ui = [
        "ui_state",
        "ui_screenshot",
        "ui_read_output",
        "ui_commands",
        "ui_wait",
        "device_list",
    ];
    ui.iter()
        .map(|t| format!("mcp__studio__{t}"))
        .chain(
            crate::platform::ai_tools::tools(cx)
                .into_iter()
                .filter(|t| t.risk == crate::platform::ai_tools::Risk::Read)
                .map(|t| format!("mcp__{}__{}", t.server, t.name)),
        )
        .collect()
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

/// The MCP servers Code Designer adds to every chat, as Claude Code's --mcp-config takes them: studio and those of
/// features (this executable in its MCP mode, told where the app listens), and each emulator's debugger whose path is
/// set. Servers
/// the user switched off (chat.disabledMcpServers, MCP Servers' In chat) are not started at all.
fn app_servers(cx: &App) -> Option<String> {
    let off = disabled_servers(cx);
    let mut servers = serde_json::Map::new();
    let own = crate::platform::ai_tools::servers(cx);
    for name in std::iter::once("studio").chain(own.iter().map(|s| s.id)) {
        if off.iter().any(|n| n == name) {
            continue;
        }
        if let Some((command, args)) = ui_control::mcp_command(cx, name) {
            servers.insert(
                name.into(),
                json!({
                    "command": command,
                    "args": args,
                    // Claude Code fills it in from its own environment (session.rs): on its command line every program
                    // on this machine could read it.
                    "env": { ui_control::TOKEN_ENV: format!("${{{}}}", ui_control::TOKEN_ENV) },
                }),
            );
        }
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
    /// Where the conversation is scrolled to, and its rows as last drawn. It follows its end until scrolled up.
    list: ListState,
    rows: Vec<Row>,
    /// What of the settings the rows' heights go by, as last drawn.
    look: Vec<bool>,
    /// Tool cards and thinking opened by the user.
    open: HashSet<String>,
    /// A question card's choices: permission id → question → labels.
    choices: HashMap<String, HashMap<String, Vec<String>>>,
    /// Pictures waiting to go with the next message.
    attachments: Vec<String>,
    /// The subagent whose own conversation is shown (its Task call's id); None for the chat.
    agent: Option<String>,
    /// When the current turn started, for the status's clock and spinner.
    busy_since: Option<Instant>,
    /// When each thinking block started and how long it took, as seen here.
    thinking: HashMap<String, (Instant, Option<Duration>)>,
    /// The task list is folded to its header.
    tasks_folded: bool,
    /// The task list closed for this TodoWrite call (it comes back with the next).
    tasks_closed: Option<String>,
    /// The picture shown large over the chat.
    preview: Option<String>,
    /// In a tab: the conversation in a column of reading width, and no pinned task list (the tab's widgets list
    /// the tasks).
    wide: bool,
    /// Find in Chat (Ctrl+F): the query's field, while open.
    find: Option<Entity<gpui_kit::component::input::InputState>>,
    /// The open folder's files, for @ (read in the background when @ is typed, again after a while).
    files: Option<(Instant, Vec<String>)>,
    files_look: Option<Task<()>>,
    /// The suggestion chosen with the arrow keys, for this text of the input; None in its place: put away with Esc.
    chosen: Option<(String, Option<usize>)>,
    /// What was copied last, shown at its button for a moment.
    copied: Option<(String, Task<()>)>,
    /// The message being asked differently: what is sent next begins a branch of the chat before it.
    editing: Option<String>,
    /// Whom the input's placeholder names.
    asks: Engine,
    /// Busy at the last draw, to tell when a turn ends.
    was_busy: bool,
    /// The next step of the spinner and shimmer, while Claude works.
    tick: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

/// How wide the conversation and the input get in a chat tab.
const COLUMN: f32 = 860.;

/// How often the spinner and shimmer move, and in a window that is not in front.
const TICK: Duration = Duration::from_millis(100);
const TICK_BEHIND: Duration = Duration::from_millis(500);

/// How long a Copy button shows that it did.
const COPIED: Duration = Duration::from_millis(1500);

/// How old the list of the folder's files may be.
const FILES_KEPT: Duration = Duration::from_secs(30);

impl ChatView {
    fn new(wide: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 12)
                .submit_on_enter(true)
                .placeholder(placeholder(Engine::chosen(cx)))
        });
        let enter = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send(window, cx);
            }
            // What was chosen, or put away, was for the text before.
            let text = this.input.read(cx).value();
            if matches!(event, InputEvent::Change)
                && this.chosen.as_ref().is_some_and(|(of, _)| **of != *text)
            {
                this.chosen = None;
            }
        });
        let session = session(cx);
        let mut view = Self {
            session: session.clone(),
            input,
            list: ListState::new(0, ListAlignment::Top, px(600.)),
            rows: Vec::new(),
            look: Vec::new(),
            open: HashSet::new(),
            choices: HashMap::new(),
            attachments: Vec::new(),
            agent: None,
            busy_since: None,
            thinking: HashMap::new(),
            tasks_folded: false,
            tasks_closed: None,
            preview: None,
            wide,
            find: None,
            files: None,
            files_look: None,
            chosen: None,
            copied: None,
            editing: None,
            asks: Engine::chosen(cx),
            was_busy: false,
            tick: None,
            _subscriptions: vec![enter],
        };
        let id = cx.entity_id();
        cx.on_release(move |_, cx| text::forget(id, cx)).detach();
        view.attach(session, cx);
        view
    }

    fn attach(&mut self, session: Entity<ChatSession>, cx: &mut Context<Self>) {
        self._subscriptions.truncate(1);
        self._subscriptions
            .push(cx.observe(&session, |_, _, cx| cx.notify()));
        self.session = session;
        text::forget(cx.entity_id(), cx);
        self.open.clear();
        self.choices.clear();
        self.show_agent(None, cx);
        self.editing = None;
        self.thinking.clear();
        self.tasks_closed = None;
        self.preview = None;
        cx.notify();
    }

    /// Shows a subagent's own conversation, or the chat's (None), at its end.
    fn show_agent(&mut self, agent: Option<String>, cx: &mut Context<Self>) {
        self.agent = agent;
        self.rows.clear();
        self.list.reset(0);
        self.follow();
        cx.notify();
    }

    /// Goes to the end of the conversation, and with it as it grows.
    fn follow(&self) {
        self.list.set_follow_mode(FollowMode::Tail);
    }

    /// Opens or folds a card, a thinking block or a run of tools, where it is on the screen.
    fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.open.remove(key) {
            self.open.insert(key.to_owned());
        }
        self.list.pause_following_tail();
        cx.notify();
    }

    /// What the input suggests now (after / or @), at most 8.
    fn suggestions(&mut self, cx: &mut Context<Self>) -> Vec<crate::platform::ai_tools::Mention> {
        let text = self.input.read(cx).value().to_string();
        if matches!(&self.chosen, Some((of, None)) if *of == text) {
            return Vec::new();
        }
        match suggest::typing(&text) {
            Some(suggest::Typing::Slash(q)) => {
                let engine = Engine::chosen(cx);
                claude_info::ensure(engine, cx);
                let caps = claude_info::answer(engine, cx);
                let mut out = suggest::commands(caps.as_ref(), &q);
                // Gemini CLI does it by itself, and only then.
                out.retain(|m| engine != Engine::Gemini || m.insert != "/compact");
                out
            }
            Some(suggest::Typing::Mention(q)) => {
                self.read_files(cx);
                let mut out = crate::platform::ai_tools::mentions(cx, &q);
                if let Some((_, files)) = &self.files {
                    out.extend(suggest::file_mentions(files, &q));
                }
                out.truncate(8);
                out
            }
            None => Vec::new(),
        }
    }

    /// Reads the open folder's files again when they were read a while ago. A big folder takes long: what was read
    /// before is offered until then.
    fn read_files(&mut self, cx: &mut Context<Self>) {
        let fresh = |(at, _): &(Instant, _)| at.elapsed() < FILES_KEPT;
        if self.files_look.is_some() || self.files.as_ref().is_some_and(fresh) {
            return;
        }
        let folder = crate::contrib::files::folder(cx);
        self.files_look = Some(cx.spawn(async move |this, cx| {
            let files = cx
                .background_executor()
                .spawn(async move {
                    folder
                        .map(|f| suggest::folder_files(&f, 5000))
                        .unwrap_or_default()
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.files = Some((Instant::now(), files));
                this.files_look = None;
                cx.notify();
            });
        }));
    }

    /// Which of `count` suggestions is chosen: the first until the arrow keys choose another.
    fn choice(&self, count: usize, cx: &App) -> usize {
        match &self.chosen {
            Some((of, Some(i))) if *of == *self.input.read(cx).value() => {
                (*i).min(count.saturating_sub(1))
            }
            _ => 0,
        }
    }

    fn chosen_suggestion(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let suggestions = self.suggestions(cx);
        let at = self.choice(suggestions.len(), cx);
        suggestions.get(at).map(|m| m.insert.clone())
    }

    /// Up and Down in the suggestions, around their ends; false when there are none.
    fn choose(&mut self, down: bool, cx: &mut Context<Self>) -> bool {
        let count = self.suggestions(cx).len();
        if count == 0 {
            return false;
        }
        let at = self.choice(count, cx);
        let next = if down { at + 1 } else { at + count - 1 } % count;
        self.chosen = Some((self.input.read(cx).value().to_string(), Some(next)));
        cx.notify();
        true
    }

    /// Copies a text, and shows so at its button.
    fn copy(&mut self, key: String, text: &str, cx: &mut Context<Self>) {
        cards::copy(text, cx);
        let shown = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            let _ = this.update(cx, |this, cx| {
                this.copied = None;
                cx.notify();
            });
        });
        self.copied = Some((key, shown));
        cx.notify();
    }

    /// A Copy button's picture: a tick for a moment after it was used.
    fn copy_glyph(&self, key: &str) -> icons::Glyph {
        match &self.copied {
            Some((k, _)) if k == key => icons::CHECK,
            _ => icons::COPY,
        }
    }

    /// Puts a text in the input, the caret after it.
    fn put(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let end = text.len();
        self.input.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.set_selected_range(end..end, cx);
        });
    }

    /// Puts a text in the input, to go on with.
    fn start_with(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.put(text.to_owned(), window, cx);
        self.input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Puts a suggestion in place of what was typed for it.
    fn take_suggestion(&mut self, insert: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        let next = suggest::apply(&text, insert);
        self.start_with(&next, window, cx);
    }

    /// The last message the user sent, with its pictures.
    fn last_sent(&self, cx: &App) -> Option<(String, Vec<String>)> {
        let t = &self.session.read(cx).transcript;
        t.items.iter().rev().find_map(|i| match i {
            ChatItem::User {
                id,
                text,
                queued: false,
            } => {
                let pictures = t.images.get(id).cloned().unwrap_or_default();
                (!text.is_empty() || !pictures.is_empty()).then(|| (text.clone(), pictures))
            }
            _ => None,
        })
    }

    /// Sends a message as if typed (Retry, Compact).
    fn send_text(&mut self, text: String, pictures: Vec<String>, cx: &mut Context<Self>) {
        let options = options(cx);
        storage::set("chat.active", self.session.read(cx).id.as_str());
        self.session
            .update(cx, |s, cx| s.send(text, pictures, options, cx));
        if self.agent.is_some() {
            self.show_agent(None, cx);
        }
        self.follow();
    }

    fn toggle_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_none() {
            let field = cx.new(|cx| {
                gpui_kit::component::input::InputState::new(window, cx).placeholder("Find in chat")
            });
            field.update(cx, |s, cx| s.focus(window, cx));
            let changed = cx.subscribe(&field, |_, _, _: &InputEvent, cx| cx.notify());
            self._subscriptions.push(changed);
            self.find = Some(field);
        }
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }
        let options = options(cx);
        let attachments = std::mem::take(&mut self.attachments);
        self.input.update(cx, |s, cx| s.set_value("", window, cx));
        if let Some(item) = self.editing.take() {
            let config = accounts::config_dir(&options.auth);
            if let Some(branch) = self.session.read(cx).branched(&item, &config) {
                // This view changes to the branch, so once it is no longer being updated.
                cx.defer(move |cx| {
                    let branch = cx.new(|_| branch);
                    open_session(branch.clone(), cx);
                    branch.update(cx, |s, cx| s.send(text, attachments, options, cx));
                });
                self.follow();
                return;
            }
        }
        storage::set("chat.active", self.session.read(cx).id.as_str());
        self.session
            .update(cx, |s, cx| s.send(text, attachments, options, cx));
        if self.agent.is_some() {
            self.show_agent(None, cx);
        }
        self.follow();
    }

    /// Adds pictures to the next message (files that are not images are left out).
    fn attach_pictures(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) {
        for p in paths {
            if let Some(kept) = images::store_file(p) {
                let kept = kept.to_string_lossy().into_owned();
                if !self.attachments.contains(&kept) {
                    self.attachments.push(kept);
                }
            }
        }
        cx.notify();
    }

    /// A picture on the clipboard, attached (Ctrl+V); false when there is none.
    fn paste_picture(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) => {
                    let kept = match image.format {
                        ImageFormat::Png
                        | ImageFormat::Jpeg
                        | ImageFormat::Gif
                        | ImageFormat::Webp => {
                            images::store(&image.bytes, image.format.mime_type())
                        }
                        // Bitmaps and the rest go as PNG.
                        _ => ::image::load_from_memory(&image.bytes).ok().and_then(|d| {
                            let mut png = std::io::Cursor::new(Vec::new());
                            d.write_to(&mut png, ::image::ImageFormat::Png).ok()?;
                            images::store(&png.into_inner(), "image/png")
                        }),
                    };
                    if let Some(kept) = kept {
                        self.attachments.push(kept.to_string_lossy().into_owned());
                        cx.notify();
                        return true;
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    let pictures: Vec<PathBuf> = paths
                        .paths()
                        .iter()
                        .filter(|p| images::media_type(p).is_some())
                        .cloned()
                        .collect();
                    if !pictures.is_empty() {
                        self.attach_pictures(&pictures, cx);
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn pick_pictures(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| this.attach_pictures(&paths, cx));
            }
        })
        .detach();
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

/// The box code and other mono text is shown in.
fn mono_box() -> gpui_kit::Div {
    div()
        .px(px(8.))
        .py(px(6.))
        .rounded(px(4.))
        .bg(theme::editor_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(12.))
}

/// Longer texts stay plain: colours and links are for what one reads.
const MOST_COLOURED: usize = 60_000;

/// Code or a tool's answer as mono text in its colours, its addresses links that open Disassembly there.
fn code_block(id: impl Into<SharedString>, text: &str, how: &As) -> gpui_kit::Div {
    let text = text.trim_end();
    mono_box().child(if text.len() > MOST_COLOURED {
        text::plain(id, text)
    } else {
        text::code(id, text, how)
    })
}

/// How a call's result is coloured: a file read in its language, a script as one, the rest by its lines.
fn result_as(name: &str, input: &Value) -> As {
    if name == "Read" {
        let path = input.get("file_path").and_then(Value::as_str);
        return As::Numbered(code::language_of(path.unwrap_or_default()).to_owned());
    }
    match look::mcp_parts(name) {
        Some(("studio", "code_to_cds" | "cheat_list_get")) => As::Lang("cds".into()),
        _ => As::Output,
    }
}

/// A call's result: its text in its colours.
fn result_block(id: &str, name: &str, input: &Value, result: &str) -> gpui_kit::Div {
    if result.is_empty() {
        return mono_box().child("(no output)");
    }
    code_block(format!("out-{id}"), result, &result_as(name, input))
}

/// A call's input, all of it: code as code, each other argument on its line.
fn input_block(id: &str, name: &str, input: &Value) -> AnyElement {
    let Some(map) = input.as_object().filter(|m| !m.is_empty()) else {
        return mono_box()
            .child(text::plain(
                format!("in-{id}"),
                &serde_json::to_string_pretty(input).unwrap_or_default(),
            ))
            .into_any_element();
    };
    let studio = look::mcp_parts(name).is_some_and(|(server, _)| server == "studio");
    let mut rows = div().flex().flex_col().gap(px(4.));
    let mut lines = div().flex().flex_col();
    let mut any = false;
    let mut blocks = Vec::new();
    for (key, value) in map {
        let block = match value {
            Value::String(s) => {
                let lang = match key.as_str() {
                    "command" => Some("bash"),
                    "source" | "code" | "codes" if studio => Some("cds"),
                    _ if s.contains('\n') => Some("plaintext"),
                    _ => None,
                };
                lang.map(|l| (s.clone(), l))
            }
            Value::Array(_) | Value::Object(_) => Some((
                serde_json::to_string_pretty(value).unwrap_or_default(),
                "json",
            )),
            _ => None,
        };
        match block {
            Some((text, lang)) => blocks.push((key.clone(), text, lang)),
            None => {
                any = true;
                let (text, tint) = match value {
                    Value::String(s) => (s.clone(), colour::string()),
                    other => (other.to_string(), colour::address()),
                };
                lines = lines.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_none()
                                .text_color(colour::argument())
                                .child(key.clone()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_color(tint)
                                .child(text::plain(format!("in-{id}-{key}"), &text)),
                        ),
                );
            }
        }
    }
    let one = blocks.len() == 1 && map.len() == 1;
    if any {
        rows = rows.child(mono_box().child(lines));
    }
    for (key, text, lang) in blocks {
        let block = code_block(format!("in-{id}-{key}"), &text, &As::Lang(lang.into()));
        rows = rows
            .when(!one, |d| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .font_family(theme::MONO_FONT)
                        .text_color(colour::argument())
                        .child(key),
                )
            })
            .child(block);
    }
    rows.into_any_element()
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

/// A small text button in a card's or a code block's corner.
/// Quieter than [`muted`]: what is there when looked for.
fn faint() -> Rgba {
    Rgba { a: 0.6, ..muted() }
}

/// A small picture to click, as Claude's under a message.
fn quiet_button(
    id: impl Into<SharedString>,
    glyph: icons::Glyph,
    tip: &'static str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id.into())
        .size(px(24.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::toolbar_hover()))
        .child(icon(glyph, px(14.)).text_color(muted()))
        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
}

/// A round button of the input: Send and Stop.
fn round_button(
    id: &'static str,
    glyph: icons::Glyph,
    bg: Rgba,
    colour: Rgba,
    tip: &'static str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .size(px(26.))
        .ml(px(4.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(bg)
        .cursor_pointer()
        .hover(|s| s.opacity(0.85))
        .child(icon(glyph, px(15.)).text_color(colour))
        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
}

fn small_action(
    id: impl Into<SharedString>,
    label: &'static str,
    tip: &'static str,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(gpui_kit::ElementId::Name(id.into()))
        .flex_none()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(3.))
        .cursor_pointer()
        .text_color(muted())
        .hover(|s| s.bg(theme::list_hover()).text_color(theme::foreground()))
        .child(label)
        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
        .on_click(move |_, window, cx| run(window, cx))
}

const APPLY_TIP: &str = "Apply to the running game every frame, until Stop";
const SCRIPT_TIP: &str = "Open in a new editor";

/// A code block's corner: its language, Copy, and for the game's code where it goes and what it can do.
fn fence_actions(lang: &str, text: &str) -> impl IntoElement + use<> {
    let offers = cards::offers(lang, text);
    let (copy, open, apply) = (text.to_owned(), text.to_owned(), text.to_owned());
    div()
        .flex()
        .items_center()
        .gap(px(2.))
        .font_family(theme::UI_FONT)
        .text_size(px(11.))
        .when(!lang.is_empty(), |d| {
            d.child(div().pr(px(4.)).text_color(muted()).child(lang.to_owned()))
        })
        .when_some(offers.address, |d, address| {
            d.child(small_action(
                "disassembly",
                "Disassembly",
                "Show this address in the Disassembly",
                move |window, cx| links::show_code(address, window, cx),
            ))
        })
        .when(offers.script, |d| {
            d.child(small_action(
                "script",
                "Open as Script",
                SCRIPT_TIP,
                move |window, cx| cards::open_text(open.clone(), window, cx),
            ))
            .child(small_action("apply", "Apply", APPLY_TIP, move |_, cx| {
                cards::apply("Chat", Some(&apply), "Chat", None, cx)
            }))
            .child(small_action(
                "stop",
                "Stop",
                "Stop applying the code last applied from a reply",
                |_, cx| cards::stop("Chat", cx),
            ))
        })
        .child(small_action(
            "copy",
            "Copy",
            "Copy the code",
            move |_, cx| cards::copy(&copy, cx),
        ))
}

/// How high a line of an edit is.
const DIFF_LINE: f32 = 18.;

/// An edit's changed lines, in the file's language over what was removed and added.
fn diff_lines(id: &str, lines: Diff, lang: &str, cx: &App) -> gpui_kit::Div {
    const MAX: usize = 60;
    let more = lines.len().saturating_sub(MAX);
    // Each side coloured as a whole, so a comment or string over lines keeps its colour.
    let side = |other: DiffKind| {
        let mut text = String::new();
        let mut starts = Vec::new();
        for (kind, line) in lines.iter().take(MAX) {
            starts.push(text.len());
            if *kind != other {
                text.push_str(line);
                text.push('\n');
            }
        }
        (code::shown(&text, &As::Lang(lang.to_owned()), cx), starts)
    };
    let (old, new) = (side(DiffKind::Added), side(DiffKind::Removed));
    // One text over the lines' colours, so a selection runs over them.
    let (mut code, mut runs) = (String::new(), Vec::new());
    let mut rows = Vec::new();
    for (i, (kind, text)) in lines.iter().take(MAX).enumerate() {
        let (runs_of, starts) = if *kind == DiffKind::Removed {
            &old
        } else {
            &new
        };
        let (start, end) = (starts[i], starts[i] + text.len());
        let first = runs_of.partition_point(|(r, _)| r.end <= start);
        let at = code.len();
        // A line without text of its own has no colours either.
        let own = *kind != DiffKind::Gap;
        runs.extend(
            runs_of[first..]
                .iter()
                .take_while(|(r, _)| own && r.start < end)
                .map(|(r, s)| {
                    (
                        at + r.start.max(start) - start..at + r.end.min(end) - start,
                        *s,
                    )
                }),
        );
        code.push_str(text);
        code.push('\n');
        let (mark, bg, tint) = match kind {
            DiffKind::Added => ("+", rgba(0x2ea04333), rgb(0x89d185)),
            DiffKind::Removed => ("-", rgba(0xf8514933), rgb(0xf48771)),
            DiffKind::Same => (" ", rgba(0), muted()),
            DiffKind::Gap => ("⋯", rgba(0), muted()),
        };
        rows.push(
            div()
                .h(px(DIFF_LINE))
                .px(px(8.))
                .bg(bg)
                .text_color(tint)
                .child(mark),
        );
    }
    code.pop();
    div()
        .py(px(4.))
        .rounded(px(4.))
        .bg(theme::editor_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(12.))
        .line_height(px(DIFF_LINE))
        .child(
            div().relative().children(rows).child(
                div()
                    .absolute()
                    .top_0()
                    .left(px(22.))
                    .right(px(8.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(text::plain(format!("diff-{id}"), &code).runs(runs)),
            ),
        )
        .when(more > 0, |d| {
            d.child(
                div()
                    .px(px(8.))
                    .text_color(muted())
                    .child(format!("… {more} more lines")),
            )
        })
}

/// A call's input as its row and its approval show it: an edit as what it changes, else its arguments.
fn call_input(id: &str, name: &str, input: &Value, cx: &App) -> AnyElement {
    match edit_diff(input) {
        Some(lines) => {
            let path = input.get("file_path").and_then(Value::as_str);
            let lang = code::language_of(path.unwrap_or_default());
            diff_lines(id, lines, lang, cx).into_any_element()
        }
        None => input_block(id, name, input),
    }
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

/// A card: its title and buttons, then what it is about.
fn render_card(id: &str, card: &cards::Card, cx: &App) -> AnyElement {
    use cards::Card;
    let head = |glyph, title: String, detail: String| {
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(4.))
            .bg(colour::toolbar())
            .border_b_1()
            .border_color(colour::border())
            .text_size(px(12.))
            .child(icon(glyph, px(14.)).text_color(colour::label()))
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_color(muted())
                    .child(detail),
            )
    };
    let actions = |list: Vec<AnyElement>| div().flex().text_size(px(11.)).children(list);
    let key = |what: &str| format!("card-{what}-{id}");
    let copy = |text: &str| {
        let text = text.to_owned();
        small_action(key("copy"), "Copy", "Copy the text", move |_, cx| {
            cards::copy(&text, cx)
        })
        .into_any_element()
    };
    let script = |text: &str| {
        let text = text.to_owned();
        small_action(
            key("script"),
            "Open as Script",
            SCRIPT_TIP,
            move |window, cx| cards::open_text(text.clone(), window, cx),
        )
        .into_any_element()
    };
    let body = |text: &str, how: As| {
        div()
            .id(SharedString::from(key("body")))
            .max_h(px(220.))
            // Lines stay whole: a listing or a dump is read down its columns.
            .overflow_scroll()
            .whitespace_nowrap()
            .flex()
            .child(
                code_block(key("text"), text, &how)
                    .flex_none()
                    .min_w_full()
                    .rounded(px(0.)),
            )
    };
    let at = |address: &Option<u64>| address.map_or(String::new(), |a| format!("{a:08X}"));
    let frame = div()
        .rounded(px(6.))
        .overflow_hidden()
        .border_1()
        .border_color(colour::border());
    match card {
        Card::Code {
            address,
            text,
            script: is_script,
        } => {
            let mut list = Vec::new();
            if let Some(a) = *address {
                list.push(
                    small_action(
                        key("go"),
                        "Disassembly",
                        "Show this address in the Disassembly",
                        move |window, cx| links::show_code(a, window, cx),
                    )
                    .into_any_element(),
                );
            }
            if *is_script {
                list.push(script(text));
            }
            list.push(copy(text));
            let (title, how) = if *is_script {
                ("Script", As::Lang("cds".into()))
            } else {
                ("Code", As::Output)
            };
            frame
                .child(head(icons::FILE_CODE, title.into(), at(address)).child(actions(list)))
                .child(body(text, how))
        }
        Card::Memory { address, text } => {
            let mut list = Vec::new();
            if let Some(a) = *address {
                list.push(
                    small_action(
                        key("go"),
                        "Memory",
                        "Show this address in Memory",
                        move |window, cx| links::show_memory(a, window, cx),
                    )
                    .into_any_element(),
                );
            }
            list.push(copy(text));
            frame
                .child(head(icons::FILE_BINARY, "Memory".into(), at(address)).child(actions(list)))
                .child(body(text, As::Output))
        }
        Card::Cheat {
            name,
            place,
            notes,
            source,
            engine,
            list: in_list,
            said,
        } => {
            let mut list = Vec::new();
            let (e, s, n, l) = (
                engine.clone(),
                source.clone(),
                name.clone(),
                in_list.clone(),
            );
            list.push(
                small_action(key("apply"), "Apply", APPLY_TIP, move |_, cx| {
                    cards::apply(&e, s.as_deref(), &n, l.as_deref(), cx)
                })
                .into_any_element(),
            );
            let e = engine.clone();
            list.push(
                small_action(
                    key("stop"),
                    "Stop",
                    "Stop applying it to the running game",
                    move |_, cx| cards::stop(&e, cx),
                )
                .into_any_element(),
            );
            if let Some(source) = source {
                list.push(script(source));
                list.push(copy(source));
            }
            list.push(
                small_action(
                    key("manager"),
                    "Cheat Manager",
                    "Open the Cheat Manager",
                    |window, cx| commands::execute("console.cheatManager", window, cx),
                )
                .into_any_element(),
            );
            frame
                .child(head(icons::WAND, name.clone(), place.clone()).child(actions(list)))
                .when(!notes.is_empty(), |d| {
                    d.child(
                        div()
                            .px(px(8.))
                            .py(px(4.))
                            .text_size(px(12.))
                            .text_color(muted())
                            .child(notes.clone()),
                    )
                })
                .when_some(source.as_deref(), |d, source| {
                    d.child(body(source, As::Lang("cds".into())))
                })
                .when(!said.is_empty(), |d| {
                    // The compiled codes, or where it went.
                    d.child(
                        code_block(key("said"), said, &As::Output)
                            .rounded(px(0.))
                            .border_t_1()
                            .border_color(colour::border()),
                    )
                })
        }
        Card::Graph { root, cpu, text } => {
            let list = vec![
                graph_card::callers_button(id, root.address, cpu.clone()),
                copy(text),
            ];
            frame
                .child(
                    head(icons::LIST_TREE, "Call graph".into(), root.name.clone())
                        .child(actions(list)),
                )
                .child(graph_card::body(id, root, cpu))
        }
        Card::Struct(object) => {
            let address = object.address;
            let state = struct_card::state(object, cx);
            let list = vec![
                small_action(
                    key("go"),
                    "Memory",
                    "Show this object in Memory",
                    move |window, cx| links::show_memory(address, window, cx),
                )
                .into_any_element(),
            ];
            frame
                .child(
                    head(
                        icons::SYMBOL_FIELD,
                        object.name.clone(),
                        format!("{address:08X} \u{b7} {state}"),
                    )
                    .child(actions(list)),
                )
                .child(struct_card::body(id, object, cx))
        }
        Card::Labels { labels, said } => {
            const MAX: usize = 12;
            let more = labels.len().saturating_sub(MAX);
            let manager = small_action(
                key("manager"),
                "Label Manager",
                "Open the Label Manager",
                |window, cx| commands::execute("console.labelManager", window, cx),
            )
            .into_any_element();
            let title = match labels.len() {
                1 => "Label".to_owned(),
                n => format!("{n} labels"),
            };
            frame
                .child(head(icons::TAG, title, said.clone()).child(actions(vec![manager])))
                .child(
                    mono_box()
                        .rounded(px(0.))
                        .children(labels.iter().take(MAX).enumerate().map(|(i, l)| {
                            let address = crate::platform::ai_tools::parse_hex(&l.address);
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("label-{id}-{i}")))
                                        .flex_none()
                                        .cursor_pointer()
                                        .text_color(colour::address())
                                        .hover(|s| s.underline())
                                        .child(address.map_or_else(
                                            || l.address.clone(),
                                            |a| format!("{a:08X}"),
                                        ))
                                        .on_click(move |_, window, cx| {
                                            if let Some(a) = address {
                                                links::show_code(a, window, cx)
                                            }
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(colour::label())
                                        .child(l.name.clone()),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_color(crate::platform::code_colors::current().comment)
                                        .child(l.comment.clone()),
                                )
                        }))
                        .when(more > 0, |d| {
                            d.child(div().text_color(muted()).child(format!("… {more} more")))
                        }),
                )
        }
    }
    .into_any_element()
}

// ── The view ────────────────────────────────────────────────────────────────

impl ChatView {
    fn render_item(&mut self, item: &ChatItem, cx: &mut Context<Self>) -> Option<AnyElement> {
        Some(match item {
            ChatItem::User { id, text, queued } => {
                let pictures = self.pictures(id, cx);
                let item_id = id.clone();
                let id = id.clone();
                let group = SharedString::from(format!("message-{id}"));
                div()
                    .group(group.clone())
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(4.))
                    .children(pictures)
                    .when(!text.is_empty(), |d| {
                        d.child(
                            div()
                                .max_w(gpui_kit::relative(0.88))
                                .px(px(12.))
                                .py(px(8.))
                                .rounded(px(12.))
                                .bg(theme::input_bg())
                                .when(*queued, |d| d.opacity(0.7))
                                .children(stop_card::message(&id, text))
                                .when(*queued, |d| {
                                    d.child(
                                        div()
                                            .mt(px(4.))
                                            .flex()
                                            .gap(px(6.))
                                            .text_size(px(11.))
                                            .text_color(muted())
                                            .child("Queued: sent when this turn ends")
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("unqueue-{id}")))
                                                    .text_color(theme::text_link())
                                                    .cursor_pointer()
                                                    .child("Remove")
                                                    .on_click(cx.listener(
                                                        move |this, _: &ClickEvent, _, cx| {
                                                            this.session.update(cx, |s, cx| {
                                                                s.unqueue(&id, cx)
                                                            })
                                                        },
                                                    )),
                                            ),
                                    )
                                }),
                        )
                    })
                    .when(!*queued && !text.is_empty(), |d| {
                        let id = item_id;
                        let restorable = self.session.read(cx).can_restore(&id);
                        let (copy, edit) = (text.clone(), text.clone());
                        let (restore_id, edit_id) = (id.clone(), id.clone());
                        let key = format!("copy-{id}");
                        // Shown while the mouse is on the message; their room is always there.
                        d.child(
                            div()
                                .flex()
                                .gap(px(2.))
                                .mb(px(-8.))
                                .opacity(0.)
                                .group_hover(group.clone(), |s| s.opacity(1.))
                                .when(restorable, |d| {
                                    d.child(
                                        quiet_button(
                                            format!("restore-{id}"),
                                            icons::DISCARD,
                                            "Restore the files to before this message",
                                        )
                                        .on_click(
                                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                let id = restore_id.clone();
                                                this.session
                                                    .update(cx, |s, cx| s.restore_to(&id, cx));
                                            }),
                                        ),
                                    )
                                })
                                .child(
                                    quiet_button(
                                        format!("edit-msg-{id}"),
                                        icons::EDIT,
                                        "Ask this differently, in a branch of the chat from here",
                                    )
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            let pictures = this
                                                .session
                                                .read(cx)
                                                .transcript
                                                .images
                                                .get(&edit_id)
                                                .cloned();
                                            this.attachments = pictures.unwrap_or_default();
                                            this.editing = Some(edit_id.clone());
                                            this.start_with(&edit, window, cx);
                                        },
                                    )),
                                )
                                .child(
                                    quiet_button(key.clone(), self.copy_glyph(&key), "Copy")
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.copy(key.clone(), &copy, cx)
                                            },
                                        )),
                                ),
                        )
                    })
                    .into_any_element()
            }
            ChatItem::Text { id, text, parent } => {
                let live = self.is_live(id, cx);
                let shown = if live { text::whole_words(text) } else { text };
                div()
                    .when(parent.is_some() && self.agent.is_none(), |d| d.ml(px(18.)))
                    .child(text::markdown(format!("md-{id}"), shown).live(live))
                    .into_any_element()
            }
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
                            .children(self.thinking_label(id, cx))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.toggle(&key, cx);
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
                                .child(text::plain(format!("thought-{id}"), text)),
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
                    if view_on(cx, "chat.view.tasks") {
                        return Some(self.render_tasks_line(id, input, cx));
                    }
                    return Some(self.render_todos(input));
                }
                if session::is_agent_tool(name) && view_on(cx, "chat.view.agentCards") {
                    return Some(self.render_agent_card(id, input, *status, cx));
                }
                if !configuration::get_bool(cx, "chat.view.classic") {
                    return Some(self.render_tool_row(item, cx));
                }
                let d = describe_tool(name, input);
                let open = self.open.contains(id);
                let key = id.clone();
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
                                this.toggle(&key, cx);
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
                                .child(call_input(id, name, input, cx))
                                .when_some(result.clone(), |el, r| {
                                    el.child(label("Result")).child(
                                        div()
                                            .id(SharedString::from(format!("result-{id}")))
                                            .max_h(px(260.))
                                            .overflow_y_scroll()
                                            .child(result_block(id, name, input, &r)),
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
                id,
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
                        id,
                        !text.as_deref().is_some_and(session::is_stopped),
                        text.as_deref().unwrap_or("The request failed."),
                    ));
                }
                if !configuration::get_bool(cx, "chat.view.classic") {
                    return self.render_turn_footer(item, cx);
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
                    .when(!configuration::get_bool(cx, "chat.view.classic"), |d| {
                        d.font_family(theme::MONO_FONT)
                    })
                    .child(parts.join(" · "))
                    .into_any_element()
            }
            ChatItem::Hook {
                id,
                event,
                name,
                status,
                output,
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
                            .child(text::plain(format!("hook-{id}"), &o)),
                    )
                })
                .into_any_element(),
            ChatItem::Notice { id, error, text } => notice(id, *error, text),
            ChatItem::Other { value, .. }
                if value.get("kind").and_then(Value::as_str) == Some("edits") =>
            {
                self.render_edits(value, cx)
            }
            ChatItem::Other { value, .. }
                if value.get("kind").and_then(Value::as_str) == Some("patch") =>
            {
                return patch_card::render(value, self.session.clone());
            }
            ChatItem::Other { .. } => return None,
        })
    }

    /// A turn's changed files, each with Keep and Undo, as VS Code's chat edits; and the game state kept before
    /// the turn changed the game, to load again.
    fn render_edits(&self, value: &Value, cx: &mut Context<Self>) -> AnyElement {
        let owner: SharedString = value
            .get("userItemId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
            .into();
        let files: Vec<(String, String, bool)> = value
            .get("files")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|f| {
                Some((
                    f.get("path")?.as_str()?.to_owned(),
                    f.get("status")?.as_str()?.to_owned(),
                    f.get("created").and_then(Value::as_bool).unwrap_or(false),
                ))
            })
            .collect();
        let state = value
            .get("state")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let loaded = value
            .get("stateLoaded")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let pending = files.iter().filter(|f| f.1 == "changed").count();
        let live = self.session.read(cx).edits_live(&owner);
        let session = self.session.clone();
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(5.))
            .bg(rgba(0x00000030))
            .child(div().flex_1().child(match files.len() {
                0 => "The game was changed".to_owned(),
                1 => "1 file changed".to_owned(),
                n => format!("{n} files changed"),
            }))
            .when(pending > 0 && live, |d| {
                let (a, b) = (session.clone(), session.clone());
                let (o1, o2) = (owner.clone(), owner.clone());
                d.child(
                    button(format!("keep-all-{owner}"), "Keep", true)
                        .on_click(move |_, _, cx| a.update(cx, |s, cx| s.keep_edit(&o1, None, cx))),
                )
                .child(
                    button(format!("undo-all-{owner}"), "Undo", false)
                        .on_click(move |_, _, cx| b.update(cx, |s, cx| s.undo_edit(&o2, None, cx))),
                )
            });
        let rows = files
            .into_iter()
            .enumerate()
            .map(|(i, (path, status, created))| {
                let name = std::path::Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone());
                let open = path.clone();
                let (a, b) = (session.clone(), session.clone());
                let (o1, o2) = (owner.clone(), owner.clone());
                let (pa, pb) = (
                    std::path::PathBuf::from(&path),
                    std::path::PathBuf::from(&path),
                );
                div()
                    .id(SharedString::from(format!("edit-{owner}-{i}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(3.))
                    .child(
                        div()
                            .id(SharedString::from(format!("edit-open-{owner}-{i}")))
                            .flex_1()
                            .cursor_pointer()
                            .text_color(theme::text_link())
                            .child(format!("{name}{}", if created { " (new)" } else { "" }))
                            .on_click(move |_, window, cx| {
                                crate::contrib::files::open_file(
                                    std::path::Path::new(&open),
                                    true,
                                    window,
                                    cx,
                                )
                            }),
                    )
                    .child(div().text_color(muted()).text_size(px(11.)).child(
                        match status.as_str() {
                            "kept" => "Kept",
                            "undone" => "Undone",
                            _ => "",
                        },
                    ))
                    .when(status == "changed" && live, |d| {
                        d.child(button(format!("keep-{owner}-{i}"), "Keep", false).on_click(
                            move |_, _, cx| a.update(cx, |s, cx| s.keep_edit(&o1, Some(&pa), cx)),
                        ))
                        .child(
                            button(format!("undo-{owner}-{i}"), "Undo", false).on_click(
                                move |_, _, cx| {
                                    b.update(cx, |s, cx| s.undo_edit(&o2, Some(&pb), cx))
                                },
                            ),
                        )
                    })
            });
        let state_row = state.map(|p3| {
            let s = session.clone();
            let o3 = owner.clone();
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(8.))
                .py(px(3.))
                .child(div().flex_1().text_color(muted()).child(if loaded {
                    "The game was put back to before this turn."
                } else {
                    "The game's state was saved before it was changed."
                }))
                .when(!loaded, |d| {
                    d.child(
                        button(format!("load-state-{owner}"), "Load It", false).on_click(
                            move |_, _, cx| {
                                s.update(cx, |s, cx| {
                                    s.load_state(&o3, std::path::PathBuf::from(&*p3), cx)
                                })
                            },
                        ),
                    )
                })
        });
        div()
            .border_1()
            .border_color(theme::input_border())
            .rounded(px(4.))
            .overflow_hidden()
            .text_size(px(12.))
            .child(header)
            .children(rows)
            .children(state_row)
            .into_any_element()
    }

    /// Pictures as a row of thumbnails (a click shows one large), or a note of how many when thumbnails are off.
    fn picture_row(
        &self,
        key: &str,
        paths: Vec<String>,
        size: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if paths.is_empty() {
            return None;
        }
        if !view_on(cx, "chat.view.thumbnails") {
            return Some(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(11.5))
                    .text_color(muted())
                    .child(icon(icons::DEVICE_CAMERA, px(13.)).text_color(muted()))
                    .child(format!(
                        "{} picture{}",
                        paths.len(),
                        if paths.len() == 1 { "" } else { "s" }
                    ))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(6.))
                .children(paths.into_iter().enumerate().map(|(i, path)| {
                    let shown = path.clone();
                    div()
                        .id(SharedString::from(format!("pic-{key}-{i}")))
                        .debug_selector(|| format!("pic-{key}-{i}"))
                        .size(px(size))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .border_1()
                        .border_color(colour::border())
                        .bg(rgba(0x0000004d))
                        .cursor_pointer()
                        .hover(|s| s.border_color(colour::current()))
                        .child(
                            img(PathBuf::from(&path))
                                .size_full()
                                .object_fit(ObjectFit::Cover),
                        )
                        .tooltip(move |w, cx| Tooltip::new(path.clone()).build(w, cx))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.preview = Some(shown.clone());
                            cx.notify();
                        }))
                }))
                .into_any_element(),
        )
    }

    /// An item's pictures: what the user attached or a tool returned.
    fn pictures(&self, id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let paths = self
            .session
            .read(cx)
            .transcript
            .images
            .get(id)
            .cloned()
            .unwrap_or_default();
        self.picture_row(id, paths, 88., cx)
    }

    /// "Thought for 12s", a shimmering "Thinking…" while it goes on, or "Thinking" for a saved chat.
    /// Whether Claude is still writing this item.
    fn is_live(&self, id: &str, cx: &App) -> bool {
        let s = self.session.read(cx);
        s.busy && s.transcript.items.last().is_some_and(|i| i.id() == id)
    }

    fn thinking_label(&self, id: &str, cx: &App) -> Vec<AnyElement> {
        let fancy = view_on(cx, "chat.view.status");
        match self.thinking.get(id) {
            Some((_, Some(took))) if fancy => {
                vec![format!("Thought for {}", look::elapsed_text(*took)).into_any_element()]
            }
            Some((start, None)) if fancy => {
                vec![shimmer_text("Thinking…", start.elapsed(), muted())]
            }
            _ => vec!["Thinking".into_any_element()],
        }
    }

    /// A tool call on one line, as a listing row: its state, what it does (an MCP call by server, tool and
    /// arguments), opened for its input and result. Running calls get the current line's gold.
    fn render_tool_row(&mut self, item: &ChatItem, cx: &mut Context<Self>) -> AnyElement {
        let ChatItem::Tool {
            id,
            name,
            input,
            status,
            result,
            ..
        } = item
        else {
            return div().into_any_element();
        };
        let d = describe_tool(name, input);
        let open = self.open.contains(id);
        let key = id.clone();
        let mcp = if view_on(cx, "chat.view.highlightMcp") {
            look::mcp_parts(name)
        } else {
            None
        };
        let running = *status == ToolStatus::Running;
        let since = self.busy_since.map(|t| t.elapsed()).unwrap_or_default();
        let glyph = match status {
            ToolStatus::Running => div()
                .w(px(14.))
                .flex_none()
                .font_family(theme::MONO_FONT)
                .text_color(colour::current())
                .child(look::spinner_frame(since))
                .into_any_element(),
            other => div()
                .flex_none()
                .child(status_mark(*other))
                .into_any_element(),
        };
        let what: AnyElement = match mcp {
            Some((server, tool)) => {
                let tint = look::server_colour(server);
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(theme::MONO_FONT)
                    .child(
                        div()
                            .flex_none()
                            .px(px(5.))
                            .rounded(px(3.))
                            .text_size(px(10.5))
                            .bg(Rgba { a: 0.16, ..tint })
                            .border_1()
                            .border_color(Rgba { a: 0.45, ..tint })
                            .text_color(tint)
                            .child(server.to_owned()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(colour::mnemonic())
                            .child(tool.to_owned()),
                    )
                    .child(
                        div().flex().min_w_0().overflow_hidden().children(
                            look::argument_tokens(input, 90)
                                .into_iter()
                                .map(|(t, c)| div().text_color(c).child(t.replace(' ', "\u{a0}"))),
                        ),
                    )
                    .into_any_element()
            }
            None => div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(6.))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(div().flex_none().child(d.verb.clone()))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .font_family(theme::MONO_FONT)
                        .text_color(colour::address())
                        .child(d.target.clone().unwrap_or_default()),
                )
                .into_any_element(),
        };
        // The pictures the tool returned, as they were then: a file it read may be another picture by now.
        let paths = self
            .session
            .read(cx)
            .transcript
            .images
            .get(id)
            .cloned()
            .unwrap_or_default();
        let pictures = self.picture_row(id, paths, 120., cx);
        // Open, the row shows the same in full.
        let card = result
            .as_deref()
            .filter(|_| *status == ToolStatus::Done && !open && view_on(cx, "chat.view.cards"))
            .and_then(|r| cards::card(name, input, r));
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .id(SharedString::from(format!("tool-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff0a)))
                    .when(running, |d| {
                        d.bg(colour::running_bg())
                            .border_l_2()
                            .border_color(colour::current())
                    })
                    .child(glyph)
                    .child(what)
                    .child(
                        icon(
                            if open {
                                icons::CHEVRON_DOWN
                            } else {
                                icons::CHEVRON_RIGHT
                            },
                            px(13.),
                        )
                        .text_color(muted()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle(&key, cx);
                    })),
            )
            .when(open, |el| {
                let label = |t: &'static str| {
                    div()
                        .mt(px(4.))
                        .mb(px(2.))
                        .text_size(px(10.5))
                        .font_family(theme::MONO_FONT)
                        .text_color(colour::label())
                        .child(t)
                };
                el.child(
                    div()
                        .ml(px(22.))
                        .px(px(10.))
                        .pb(px(8.))
                        .pt(px(2.))
                        .rounded(px(6.))
                        .bg(colour::panel())
                        .border_1()
                        .border_color(colour::border())
                        .child(
                            div()
                                .mt(px(4.))
                                .text_size(px(10.5))
                                .font_family(theme::MONO_FONT)
                                .text_color(colour::mnemonic())
                                .child(name.clone()),
                        )
                        .child(label("INPUT"))
                        .child(call_input(id, name, input, cx))
                        .when_some(result.clone(), |el, r| {
                            el.child(label("RESULT")).child(
                                div()
                                    .id(SharedString::from(format!("result-{id}")))
                                    .max_h(px(260.))
                                    .overflow_y_scroll()
                                    .child(result_block(id, name, input, &r)),
                            )
                        }),
                )
            })
            .when_some(card, |d, c| {
                d.child(div().ml(px(22.)).child(render_card(id, &c, cx)))
            })
            .when_some(pictures, |d, p| d.child(div().ml(px(22.)).child(p)))
            .into_any_element()
    }

    /// A subagent as a card: what it was asked, what it is doing now, how many tools it ran. A click opens its own
    /// conversation.
    fn render_agent_card(
        &mut self,
        id: &str,
        input: &Value,
        status: ToolStatus,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (tools, latest) = {
            let items = &self.session.read(cx).transcript.items;
            let mine: Vec<&ChatItem> = items
                .iter()
                .filter(|i| item_parent(i) == Some(id))
                .collect();
            let tools = mine
                .iter()
                .filter(|i| matches!(i, ChatItem::Tool { .. }))
                .count();
            let latest = mine.iter().rev().find_map(|i| match i {
                ChatItem::Tool { name, input, .. } => {
                    let d = describe_tool(name, input);
                    Some(format!(
                        "→ {}{}",
                        d.verb,
                        d.target.map(|t| format!(" {t}")).unwrap_or_default()
                    ))
                }
                ChatItem::Text { text, .. } => {
                    text.lines().find(|l| !l.trim().is_empty()).map(plain_line)
                }
                _ => None,
            });
            (tools, latest)
        };
        let label = session::agent_label(input);
        let kind = input
            .get("subagent_type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let running = status == ToolStatus::Running;
        let since = self.busy_since.map(|t| t.elapsed()).unwrap_or_default();
        let key = id.to_owned();
        div()
            .id(SharedString::from(format!("agent-{id}")))
            .flex()
            .flex_col()
            .gap(px(3.))
            .px(px(10.))
            .py(px(7.))
            .rounded(px(8.))
            .bg(colour::panel())
            .border_1()
            .border_color(if running {
                Rgba {
                    a: 0.6,
                    ..colour::current()
                }
            } else {
                colour::border()
            })
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0xffffff12)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(icons::HUBOT, px(15.)).text_color(colour::label()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .child(if running {
                        div()
                            .w(px(14.))
                            .font_family(theme::MONO_FONT)
                            .text_color(colour::current())
                            .child(look::spinner_frame(since))
                            .into_any_element()
                    } else {
                        status_mark(status)
                    })
                    .child(icon(icons::CHEVRON_RIGHT, px(13.)).text_color(muted())),
            )
            .child(
                div()
                    .pl(px(23.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .when(!kind.is_empty(), |d| {
                        d.child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .rounded(px(3.))
                                .font_family(theme::MONO_FONT)
                                .text_size(px(10.5))
                                .text_color(colour::label())
                                .bg(rgba(0x4ec9b01f))
                                .child(kind),
                        )
                    })
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(11.))
                            .text_color(muted())
                            .child(format!("{tools} tool{}", if tools == 1 { "" } else { "s" })),
                    ),
            )
            .child(
                div()
                    .pl(px(23.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.5))
                    .text_color(if running { colour::target() } else { muted() })
                    .child(latest.unwrap_or_else(|| {
                        if running {
                            "Starting…".into()
                        } else {
                            "Open to see what it did".into()
                        }
                    })),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.show_agent(Some(key.clone()), cx);
            }))
            .into_any_element()
    }

    /// A task-list update in the conversation: one quiet line (the list itself is pinned above the input).
    fn render_tasks_line(&mut self, id: &str, input: &Value, cx: &mut Context<Self>) -> AnyElement {
        let todos = look::todos(input);
        let done = todos.iter().filter(|t| t.1 == "completed").count();
        let open = self.open.contains(id);
        let key = id.to_owned();
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .id(SharedString::from(format!("tasks-{id}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff0a)))
                    .child(icon(icons::CHECKLIST, px(14.)).text_color(colour::label()))
                    .child("Updated tasks")
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .text_color(colour::address())
                            .child(format!("{done}/{}", todos.len())),
                    )
                    .child(div().flex_1())
                    .child(
                        icon(
                            if open {
                                icons::CHEVRON_DOWN
                            } else {
                                icons::CHEVRON_RIGHT
                            },
                            px(13.),
                        )
                        .text_color(muted()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle(&key, cx);
                    })),
            )
            .when(open, |d| {
                d.child(div().ml(px(22.)).child(self.render_todos(input)))
            })
            .into_any_element()
    }

    /// The latest task list of what is shown, pinned above the input: its progress, folded or closed at will.
    fn render_task_panel(&mut self, busy: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !view_on(cx, "chat.view.tasks") {
            return None;
        }
        let scope = self.agent.clone();
        let items = &self.session.read(cx).transcript.items;
        let (id, input) = items.iter().rev().find_map(|i| match i {
            ChatItem::Tool {
                id,
                name,
                input,
                parent,
                ..
            } if name == "TodoWrite" && *parent == scope => Some((id.clone(), input.clone())),
            _ => None,
        })?;
        if self.tasks_closed.as_deref() == Some(id.as_str()) {
            return None;
        }
        let todos = look::todos(&input);
        if todos.is_empty() {
            return None;
        }
        let done = todos.iter().filter(|t| t.1 == "completed").count();
        let all = todos.len();
        let since = self.busy_since.map(|t| t.elapsed()).unwrap_or_default();
        let folded = self.tasks_folded;
        let close_id = id.clone();
        Some(
            div()
                .mx(px(10.))
                .mt(px(4.))
                .rounded(px(8.))
                .bg(colour::toolbar())
                .border_1()
                .border_color(colour::border())
                .text_size(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(5.))
                        .child(icon(icons::CHECKLIST, px(14.)).text_color(colour::label()))
                        .child(
                            div()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child("Tasks"),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_color(colour::address())
                                .child(format!("{done}/{all}")),
                        )
                        .child(
                            div()
                                .w(px(80.))
                                .h(px(4.))
                                .rounded(px(2.))
                                .bg(rgba(0xffffff1a))
                                .child(
                                    div()
                                        .h_full()
                                        .rounded(px(2.))
                                        .w(px(80. * done as f32 / all.max(1) as f32))
                                        .bg(if done == all {
                                            colour::done()
                                        } else {
                                            colour::current()
                                        }),
                                ),
                        )
                        .child(div().flex_1())
                        .child(
                            crate::workbench::parts::action_button(
                                "chat-tasks-fold",
                                if folded {
                                    icons::CHEVRON_UP
                                } else {
                                    icons::CHEVRON_DOWN
                                },
                            )
                            .tooltip(move |w, cx| {
                                Tooltip::new(if folded {
                                    "Show the tasks"
                                } else {
                                    "Fold the tasks"
                                })
                                .build(w, cx)
                            })
                            .on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.tasks_folded = !this.tasks_folded;
                                    cx.notify();
                                },
                            )),
                        )
                        .child(
                            crate::workbench::parts::action_button(
                                "chat-tasks-close",
                                icons::CLOSE,
                            )
                            .tooltip(|w, cx| {
                                Tooltip::new("Close (it comes back when the tasks change)")
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    this.tasks_closed = Some(close_id.clone());
                                    cx.notify();
                                },
                            )),
                        ),
                )
                .when(!folded, |d| {
                    d.child(
                        div()
                            .id("chat-tasks-list")
                            .max_h(px(160.))
                            .overflow_y_scroll()
                            .px(px(10.))
                            .pb(px(6.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(todos.into_iter().map(|(text, status)| {
                                let glyph: AnyElement = match status.as_str() {
                                    "completed" => icon(icons::CHECK, px(13.))
                                        .text_color(colour::done())
                                        .into_any_element(),
                                    "in_progress" if busy => div()
                                        .w(px(13.))
                                        .font_family(theme::MONO_FONT)
                                        .text_color(colour::current())
                                        .child(look::spinner_frame(since))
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
                                div().flex().items_center().gap(px(8.)).child(glyph).child(
                                    div()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .when(status == "completed", |d| {
                                            d.text_color(muted()).line_through()
                                        })
                                        .when(status == "in_progress", |d| {
                                            d.text_color(colour::target())
                                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        })
                                        .child(text),
                                )
                            })),
                    )
                })
                .into_any_element(),
        )
    }

    /// While Claude works: its spinner, a shimmering word, the clock and what is running.
    fn render_status(&self, cx: &App) -> AnyElement {
        let since = self.busy_since.map(|t| t.elapsed()).unwrap_or_default();
        if !view_on(cx, "chat.view.status") {
            return div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(muted())
                .child(icon(icons::LOADING, px(14.)).text_color(muted()))
                .child("Working…")
                .into_any_element();
        }
        let scope = self.agent.as_deref();
        let items = &self.session.read(cx).transcript.items;
        let last = items.iter().rev().find(|i| item_parent(i) == scope);
        let thinking = matches!(last, Some(ChatItem::Thinking { .. }));
        // A thinking block says so itself, on its row.
        let word = (!thinking).then(|| look::verb(since, items.len() % 5));
        let doing = items.iter().rev().find_map(|i| match i {
            ChatItem::Tool {
                name,
                input,
                status: ToolStatus::Running,
                parent,
                ..
            } if parent.as_deref() == scope => Some(match look::mcp_parts(name) {
                Some((server, tool)) => format!("{server}.{tool}"),
                None => {
                    let d = describe_tool(name, input);
                    format!(
                        "{}{}",
                        d.verb,
                        d.target.map(|t| format!(" {t}")).unwrap_or_default()
                    )
                }
            }),
            _ => None,
        });
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(2.))
            .text_size(px(12.5))
            .child(
                div()
                    .w(px(16.))
                    .flex_none()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(15.))
                    .text_color(colour::claude())
                    .child(look::spinner_frame(since)),
            )
            .children(word.map(|w| shimmer_text(&format!("{w}…"), since, colour::claude())))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.))
                    .text_color(muted())
                    .child(format!(
                        "{}{} · Esc to stop",
                        look::elapsed_text(since),
                        doing.map(|d| format!(" · {d}")).unwrap_or_default()
                    )),
            )
            .into_any_element()
    }

    /// The pictures waiting to go with the next message, each with a way to take it off.
    fn render_attachments(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.attachments.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap(px(8.))
                .px(px(8.))
                .pt(px(8.))
                .children(
                    self.attachments
                        .clone()
                        .into_iter()
                        .enumerate()
                        .map(|(i, path)| {
                            let shown = path.clone();
                            div()
                                .relative()
                                .child(
                                    div()
                                        .id(SharedString::from(format!("attachment-{i}")))
                                        .size(px(56.))
                                        .rounded(px(6.))
                                        .overflow_hidden()
                                        .border_1()
                                        .border_color(colour::border())
                                        .cursor_pointer()
                                        .child(
                                            img(PathBuf::from(&path))
                                                .size_full()
                                                .object_fit(ObjectFit::Cover),
                                        )
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.preview = Some(shown.clone());
                                                cx.notify();
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .id(SharedString::from(format!("attachment-remove-{i}")))
                                        .absolute()
                                        .top(px(-5.))
                                        .right(px(-5.))
                                        .size(px(16.))
                                        .rounded_full()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(colour::toolbar())
                                        .border_1()
                                        .border_color(colour::border())
                                        .cursor_pointer()
                                        .child(
                                            icon(icons::CLOSE, px(10.))
                                                .text_color(theme::foreground()),
                                        )
                                        .on_click(cx.listener(
                                            move |this, _: &ClickEvent, _, cx| {
                                                this.attachments.retain(|p| *p != path);
                                                cx.notify();
                                            },
                                        )),
                                )
                        }),
                )
                .into_any_element(),
        )
    }

    /// Whether this result ended the last turn, and nothing was sent since.
    fn is_last_turn(&self, id: &str, cx: &App) -> bool {
        let s = self.session.read(cx);
        !s.busy
            && s.transcript
                .items
                .iter()
                .rev()
                .find(|i| matches!(i, ChatItem::User { .. } | ChatItem::Result { .. }))
                .is_some_and(|i| i.id() == id)
    }

    /// Under a turn, as Claude's: Copy and (the last one) Retry, then quietly its time and size, the breakdown on
    /// hover.
    fn render_turn_footer(&self, item: &ChatItem, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ChatItem::Result {
            id,
            cost_usd,
            duration_ms,
            input_tokens,
            output_tokens,
            tokens,
            ..
        } = item
        else {
            return None;
        };
        let mut tip = Vec::new();
        if let Some(ms) = duration_ms {
            tip.push(format!("Took {}", duration(*ms)));
        }
        if let Some(n) = input_tokens {
            tip.push(format!("Input: {n} tokens"));
        }
        if let Some(n) = tokens.uncached {
            tip.push(format!("  new: {n}"));
        }
        if let Some(n) = tokens.cache_read {
            tip.push(format!("  read from cache: {n}"));
        }
        if let Some(n) = tokens.cache_write {
            tip.push(format!("  written to cache: {n}"));
        }
        if let Some(n) = output_tokens {
            tip.push(format!("Output: {n} tokens"));
        }
        if let (Some(c), Some(w)) = (tokens.context, tokens.context_window) {
            tip.push(format!(
                "Context after the turn: {c} of {w} ({:.0}%)",
                c as f64 * 100. / w.max(1) as f64
            ));
        }
        if let Some(c) = cost_usd {
            tip.push(format!("Cost: ${c:.4}"));
        }
        let tip = tip.join("\n");
        let sizes: Vec<String> = [
            duration_ms.map(duration),
            input_tokens.map(|n| format!("{} in", count(n))),
            output_tokens.map(|n| format!("{} out", count(n))),
            cost_usd.map(|c| format!("${c:.3}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        let key = format!("copy-turn-{id}");
        let turn = id.clone();
        let again = self
            .is_last_turn(id, cx)
            .then(|| self.last_sent(cx))
            .flatten();
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                // The buttons' pictures stand under the text's edge.
                .ml(px(-5.))
                .child(
                    quiet_button(key.clone(), self.copy_glyph(&key), "Copy this answer").on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            let text = turn_text(&this.session.read(cx).transcript.items, &turn);
                            this.copy(key.clone(), &text, cx)
                        }),
                    ),
                )
                .when_some(again, |d, (text, pictures)| {
                    d.child(
                        quiet_button("chat-retry", icons::REFRESH, "Ask again").on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.send_text(text.clone(), pictures.clone(), cx)
                            }),
                        ),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("footer-{id}")))
                        .px(px(6.))
                        .min_w_0()
                        .truncate()
                        .text_size(px(11.))
                        .text_color(faint())
                        .hover(|s| s.text_color(muted()))
                        .child(sizes.join(" · "))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx)),
                )
                .into_any_element(),
        )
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
        let who = self.session.read(cx).engine(cx);
        let (a, b, c) = (id.to_owned(), id.to_owned(), id.to_owned());
        let project = self
            .session
            .read(cx)
            .project()
            .filter(|_| status == Answer::Pending)
            .and_then(|p| Some((allowed::key(tool, input, &p)?, p, id.to_owned())));
        Self::permission_card(status)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(icon(d.icon, px(14.)).text_color(theme::foreground()))
                    .child(div().min_w_0().child(permission_question(who.name(), tool, input))),
            )
            .child(call_input(id, tool, input, cx))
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
                    .children(project.map(|(key, folder, p)| {
                        let tip = format!(
                            "Allow this in every chat in {}: {}",
                            folder.display(),
                            allowed::title(&key)
                        );
                        button(format!("project-{p}"), "Always in This Project", false)
                            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.answer(&p, Decision::Project, None, None, cx)
                            }))
                    }))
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
        let who = self.session.read(cx).engine(cx);
        let mut card = Self::permission_card(status).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child(icon(icons::COMMENT_DISCUSSION, px(14.)).text_color(theme::foreground()))
                .child(format!("{} has a question", who.name())),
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
                    .child(format!(
                        "{}'s plan",
                        self.session.read(cx).engine(cx).name()
                    )),
            )
            .child(text::markdown(format!("plan-{id}"), &plan))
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

    fn render_input(
        &mut self,
        busy: bool,
        focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let picker = |id: &'static str,
                      key: &'static str,
                      choices: Vec<(String, String)>,
                      tip: String,
                      more: Vec<(String, PickerAction)>,
                      cx: &App| {
            let current = configuration::get_string(cx, key).to_string();
            let label: String = choices
                .iter()
                .find(|c| c.0 == current)
                .map(|c| {
                    // A model by its name alone; its id is in the list.
                    let id = c.1.rsplit(" · ").next().unwrap_or_default();
                    look::model_name(id).unwrap_or(c.1.clone())
                })
                .unwrap_or(current.clone());
            gpui_kit::component::button::Button::new(id)
                .label(label)
                .dropdown_caret(true)
                .ghost()
                .xsmall()
                .text_color(muted())
                .tooltip(tip)
                // Above its button: over it, the click that opens it could choose what comes up under the pointer.
                .dropdown_menu_with_anchor(gpui_kit::Anchor::BottomLeft, move |mut menu, _, _| {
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
                    if !more.is_empty() {
                        menu = menu.separator();
                    }
                    for (title, run) in more.clone() {
                        let item = PopupMenuItem::new(title);
                        menu = menu.item(item.on_click(move |_, window, cx| run(window, cx)));
                    }
                    menu
                })
        };
        use gpui_kit::component::Sizable;
        use gpui_kit::component::button::ButtonVariants;
        let engine = Engine::chosen(cx);
        if self.asks != engine {
            self.asks = engine;
            self.input.update(cx, |s, cx| {
                s.set_placeholder(placeholder(engine), window, cx)
            });
        }
        let engine_tip = "Who answers. The chat goes on with another one in a new conversation, which gets the messages so far as text.";
        // The account's models as Claude Code lists them (Opus · claude-opus-5-5), the chosen one kept when it is
        // not listed; the effort levels the chosen model takes.
        claude_info::ensure(engine, cx);
        let models = claude_info::models(engine, cx);
        let current = configuration::get_string(cx, engine.model_key()).to_string();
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
        let model_tip = match (chosen, claude_info::problem(engine, cx)) {
            (Some(m), _) => format!("{}: {}\n{}", m.display_name, m.resolved, m.description),
            (None, Some(p)) => format!(
                "The model the chat uses. {} did not list its models: {p}",
                engine.program()
            ),
            (None, None) if claude_info::loading(engine, cx) => {
                format!("Asking {} which models there are…", engine.program())
            }
            _ => "The model the chat uses".into(),
        };
        // An older program does not know the newest models.
        let mut model_more: Vec<(String, PickerAction)> = Vec::new();
        if let Some((_, newest)) = claude_info::update(engine, cx) {
            let program = engine.program();
            let title = format!("Update {program} to {newest} for Newer Models…");
            model_more.push((title, |window, cx| {
                claude_info::run_update(Engine::chosen(cx), window, cx)
            }));
        }
        model_more.push(("Refresh Models".into(), |_, cx| {
            claude_info::reload(Engine::chosen(cx), cx)
        }));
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
        let attachments = self.render_attachments(cx);
        let suggestions = self.suggestions(cx);
        let chosen_at = self.choice(suggestions.len(), cx);
        let ready = !self.input.read(cx).value().trim().is_empty() || !self.attachments.is_empty();
        let list = (!suggestions.is_empty()).then(|| {
            div()
                .mb(px(6.))
                .p(px(4.))
                .border_1()
                .border_color(theme::input_border())
                .rounded(px(10.))
                .bg(theme::input_bg())
                .text_size(px(12.))
                .children(suggestions.into_iter().enumerate().map(|(i, m)| {
                    let insert = m.insert.clone();
                    div()
                        .id(SharedString::from(format!("chat-suggest-{i}")))
                        .flex()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .when(i == chosen_at, |d| d.bg(rgba(0xffffff14)))
                        .hover(|d| d.bg(rgba(0xffffff18)))
                        .child(div().font_family(theme::MONO_FONT).child(m.label))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(muted())
                                .child(m.detail),
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.take_suggestion(&insert, window, cx)
                        }))
                }))
                .child(
                    div()
                        .px(px(8.))
                        .pt(px(2.))
                        .text_size(px(10.5))
                        .text_color(faint())
                        .child("↑ ↓ to choose · Enter to put in · Esc to close"),
                )
        });
        div()
            .flex_none()
            .px(px(10.))
            .pt(px(6.))
            .pb(px(10.))
            .capture_key_down(cx.listener(move |this, e: &KeyDownEvent, window, cx| {
                match e.keystroke.key.as_str() {
                    "tab" if !e.keystroke.modifiers.modified() => {
                        if let Some(insert) = this.chosen_suggestion(cx) {
                            this.take_suggestion(&insert, window, cx);
                            cx.stop_propagation();
                        }
                    }
                    _ => {}
                }
            }))
            // Up in an empty input brings back the last message, to change and send again (the input takes Up as
            // its MoveUp action, so it is caught on its way there).
            .capture_action(cx.listener(
                |this, _: &gpui_kit::component::input::MoveUp, window, cx| {
                    if this.choose(false, cx) {
                        cx.stop_propagation();
                    } else if this.input.read(cx).value().is_empty()
                        && let Some((text, _)) = this.last_sent(cx)
                    {
                        this.put(text, window, cx);
                        cx.stop_propagation();
                    }
                },
            ))
            .capture_action(
                cx.listener(|this, _: &gpui_kit::component::input::MoveDown, _, cx| {
                    if this.choose(true, cx) {
                        cx.stop_propagation();
                    }
                }),
            )
            // Enter puts in the chosen suggestion while there are some (after / or @), and does not reach the input: it
            // would send what is typed of it.
            .capture_action(cx.listener(
                |this, e: &gpui_kit::component::input::Enter, window, cx| {
                    if !e.shift
                        && !e.secondary
                        && let Some(insert) = this.chosen_suggestion(cx)
                    {
                        this.take_suggestion(&insert, window, cx);
                        cx.stop_propagation();
                    }
                },
            ))
            .children(list)
            .child(
                div()
                    .border_1()
                    .border_color(if focused {
                        rgba(0xffffff38)
                    } else {
                        theme::input_border()
                    })
                    .rounded(px(14.))
                    .pt(px(2.))
                    .bg(theme::input_bg())
                    .children(attachments)
                    .child(
                        Textarea::new(&self.input)
                            .appearance(false)
                            .text_size(px(if self.wide { 14. } else { 13. })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(2.))
                            .px(px(8.))
                            .pb(px(8.))
                            .child(
                                quiet_button(
                                    "chat-attach",
                                    icons::ADD,
                                    "Attach pictures (or paste or drop them here)",
                                )
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.pick_pictures(cx)
                                    }),
                                ),
                            )
                            .child(picker(
                                "chat-engine",
                                engine::SETTING,
                                Engine::ALL
                                    .iter()
                                    .map(|e| (e.id().to_owned(), e.name().to_owned()))
                                    .collect(),
                                engine_tip.into(),
                                Vec::new(),
                                cx,
                            ))
                            .child(picker(
                                "chat-model",
                                engine.model_key(),
                                model_choices,
                                model_tip,
                                model_more,
                                cx,
                            ))
                            .when_some(
                                engine.effort_key().filter(|_| !effort_choices.is_empty()),
                                |d, key| {
                                    d.child(picker(
                                        "chat-effort",
                                        key,
                                        effort_choices,
                                        "How hard it thinks before answering".into(),
                                        Vec::new(),
                                        cx,
                                    ))
                                },
                            )
                            .child(picker(
                                "chat-mode",
                                "chat.claude.permissionMode",
                                MODES
                                    .iter()
                                    .map(|(v, t)| (v.to_string(), t.to_string()))
                                    .collect(),
                                "What it may do without asking".into(),
                                Vec::new(),
                                cx,
                            ))
                            .child(div().flex_1())
                            .when(busy, |d| {
                                d.child(
                                    round_button(
                                        "chat-stop",
                                        icons::DEBUG_STOP,
                                        rgba(0xffffff1f),
                                        theme::foreground(),
                                        "Stop (Esc)",
                                    )
                                    .on_click(cx.listener(
                                        |this, _: &ClickEvent, _, cx| {
                                            this.session.update(cx, |s, _| s.interrupt())
                                        },
                                    )),
                                )
                            })
                            // While Claude works a message waits its turn.
                            .when(!busy || ready, |d| {
                                let (bg, colour) = if ready {
                                    (colour::claude(), rgb(0xffffff))
                                } else {
                                    (rgba(0xffffff14), faint())
                                };
                                let tip = if busy {
                                    "Send when this turn ends (Enter)"
                                } else {
                                    "Send (Enter)"
                                };
                                d.child(
                                    round_button("chat-send", icons::ARROW_UP, bg, colour, tip)
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                this.send(window, cx)
                                            },
                                        )),
                                )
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

/// Text with Claude's shimmer: a bright band moving across it.
fn shimmer_text(text: &str, elapsed: Duration, base: Rgba) -> AnyElement {
    div()
        .flex()
        .flex_none()
        .children(
            look::shimmer(text, elapsed, base, rgb(0xfff1e6))
                .into_iter()
                .map(|(c, colour)| div().text_color(colour).child(c.to_string())),
        )
        .into_any_element()
}

/// One line of markdown as plain text, for a one-line preview: no emphasis or code marks, heading or list marker.
fn plain_line(line: &str) -> String {
    let line = line.trim().trim_start_matches('#').trim_start();
    let line = line
        .strip_prefix("- ")
        .or_else(|| line.strip_prefix("* "))
        .unwrap_or(line);
    line.replace("**", "").replace("__", "").replace('`', "")
}

/// The subagent an item belongs to (its Task call), if any.
fn item_parent(item: &ChatItem) -> Option<&str> {
    match item {
        ChatItem::Text { parent, .. }
        | ChatItem::Thinking { parent, .. }
        | ChatItem::Tool { parent, .. } => parent.as_deref(),
        _ => None,
    }
}

fn notice(id: &str, error: bool, text: &str) -> AnyElement {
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
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(text::plain(format!("notice-{id}"), text)),
        )
        .into_any_element()
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (busy, model, servers) = {
            let s = self.session.read(cx);
            (
                s.busy,
                s.transcript.model.clone(),
                s.transcript.mcp_servers.clone(),
            )
        };
        // Messages a chat still had waiting when it closed come back to the input, not lost and not sent unasked.
        if !self.session.read(cx).unsent.is_empty() && self.input.read(cx).value().is_empty() {
            let unsent = self
                .session
                .update(cx, |s, _| std::mem::take(&mut s.unsent));
            let (texts, pictures): (Vec<_>, Vec<_>) = unsent.into_iter().unzip();
            self.attachments.extend(pictures.into_iter().flatten());
            let text = texts.join("\n\n");
            self.put(text, window, cx);
        }
        let classic = configuration::get_bool(cx, "chat.view.classic");
        // The turn's clock, and how long each thinking block took (as seen here).
        match (busy, self.busy_since) {
            (true, None) => self.busy_since = Some(Instant::now()),
            (false, Some(_)) => self.busy_since = None,
            _ => {}
        }
        let (query, found, agent) = self.lay_out_rows(busy, classic, cx);
        // A turn that ends while Studio is in the background flashes its taskbar button.
        if self.was_busy && !busy && !window.is_window_active() {
            flash(window);
        }
        self.was_busy = busy;
        // The spinner and shimmer move while Claude works, a few times a second: each step draws the window.
        if busy && !classic && self.tick.is_none() {
            let tick = if window.is_window_active() {
                TICK
            } else {
                TICK_BEHIND
            };
            self.tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(tick).await;
                let _ = this.update(cx, |this, cx| {
                    this.tick = None;
                    cx.notify();
                });
            }));
        }
        let meter = usage::context_meter(cx);
        let header = (agent.is_none()
            && (model.is_some() || !servers.is_empty() || meter.is_some()))
        .then(|| {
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
                .when(!classic, |d| {
                    d.bg(colour::toolbar())
                        .border_b_1()
                        .border_color(colour::border())
                        .font_family(theme::MONO_FONT)
                        .text_size(px(11.))
                })
                .when_some(model, |d, m| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon(icons::SPARKLE, px(13.)).text_color(if classic {
                                muted()
                            } else {
                                colour::claude()
                            }))
                            .child(look::model_name(&m).unwrap_or(m)),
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
                .children(
                    (self.session.read(cx).engine(cx) != Engine::Gemini).then(|| {
                        div()
                            .id("chat-compact")
                            .cursor_pointer()
                            .hover(|s| s.text_color(theme::foreground()))
                            .child("Compact")
                            .tooltip(|w, cx| {
                                Tooltip::new(
                                "Summarise the conversation so far, to free the context (/compact)",
                            )
                            .build(w, cx)
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if !this.session.read(cx).busy {
                                    this.send_text("/compact".into(), Vec::new(), cx);
                                }
                            }))
                    }),
                )
                .child(
                    div()
                        .id("chat-find")
                        .cursor_pointer()
                        .child(icon(icons::SEARCH, px(13.)).text_color(muted()))
                        .tooltip(|w, cx| Tooltip::new("Find in Chat (Ctrl+F)").build(w, cx))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.toggle_find(window, cx)
                        })),
                )
        });
        let find_bar = self.find.clone().map(|field| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.))
                .px(px(10.))
                .py(px(4.))
                .border_b_1()
                .border_color(theme::input_border())
                .child(
                    div()
                        .flex_1()
                        .child(gpui_kit::component::input::Input::new(&field)),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(muted())
                        .child(match &query {
                            Some(_) => format!("{found} found"),
                            None => String::new(),
                        }),
                )
                .child(
                    div()
                        .id("chat-find-close")
                        .cursor_pointer()
                        .child(icon(icons::CLOSE, px(13.)).text_color(muted()))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.find = None;
                            cx.notify();
                        })),
                )
        });
        // In a subagent: the way back, what it is, and what it was asked.
        let agent_bar = agent.as_ref().map(|(input, status)| {
            let label = session::agent_label(input);
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(5.))
                .bg(colour::toolbar())
                .border_b_1()
                .border_color(colour::border())
                .text_size(px(12.))
                .child(
                    div()
                        .id("chat-agent-back")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .px(px(6.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .text_color(theme::text_link())
                        .hover(|s| s.bg(rgba(0xffffff12)))
                        .child(icon(icons::ARROW_LEFT, px(13.)).text_color(theme::text_link()))
                        .child("Chat")
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.show_agent(None, cx);
                        })),
                )
                .child(icon(icons::CHEVRON_RIGHT, px(12.)).text_color(muted()))
                .child(icon(icons::HUBOT, px(14.)).text_color(colour::label()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(label),
                )
                .child(status_mark(*status))
        });
        let wide = self.wide;
        let tasks = if wide {
            None
        } else {
            self.render_task_panel(busy, cx)
        };
        let stop = stop_card::render(self, cx).map(|card| {
            div()
                .w_full()
                .when(wide, |d| d.max_w(px(COLUMN)).mx_auto())
                .child(card)
        });
        let preview = self.preview.clone().map(|path| {
            div()
                .id("chat-preview")
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .p(px(16.))
                .bg(rgba(0x000000d9))
                .cursor_pointer()
                .child(
                    img(PathBuf::from(&path))
                        .max_w_full()
                        .max_h(gpui_kit::relative(0.85))
                        .object_fit(ObjectFit::Contain),
                )
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(11.))
                        .text_color(muted())
                        .child(format!(
                            "{} · click or Esc to close",
                            std::path::Path::new(&path)
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_default()
                        )),
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.preview = None;
                    cx.notify();
                }))
        });
        let view = cx.entity();
        let focused = self.input.read(cx).focus_handle(cx).is_focused(window);
        // Scrolled up: the way back to the end, and with it as it grows.
        let end = self.rows.len().checked_sub(1);
        let below = end.is_some_and(|row| {
            self.list
                .bounds_for_item(row)
                .is_none_or(|b| b.bottom() > self.list.viewport_bounds().bottom() + px(8.))
        });
        let jump = (below && !self.list.is_following_tail()).then(|| {
            div()
                .absolute()
                .bottom(px(8.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .id("chat-to-end")
                        .debug_selector(|| "chat-to-end".into())
                        .occlude()
                        .size(px(30.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(theme::input_bg())
                        .border_1()
                        .border_color(theme::input_border())
                        .shadow_md()
                        .cursor_pointer()
                        .hover(|s| s.border_color(muted()))
                        .child(icon(icons::ARROW_DOWN, px(16.)).text_color(theme::foreground()))
                        .tooltip(|w, cx| Tooltip::new("To the end").build(w, cx))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.follow();
                            cx.notify();
                        })),
                )
        });
        div()
            .id("chat-root")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .min_h_0()
            .text_size(px(if wide { 14. } else { 13. }))
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let ks = &e.keystroke;
                if ks.key == "f" && ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.shift
                {
                    this.toggle_find(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if ks.key == "v"
                    && ks.modifiers.control
                    && !ks.modifiers.alt
                    && this.paste_picture(cx)
                {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if e.keystroke.key == "escape" {
                    if !this.suggestions(cx).is_empty() {
                        this.chosen = Some((this.input.read(cx).value().to_string(), None));
                        cx.notify();
                    } else if this.preview.take().is_some()
                        || this.find.take().is_some()
                        || this.editing.take().is_some()
                    {
                        cx.notify();
                    } else if this.session.read(cx).busy {
                        this.session.update(cx, |s, _| s.interrupt());
                    }
                }
            }))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.attach_pictures(paths.paths(), cx);
            }))
            .children(header)
            .children(find_bar)
            .children(agent_bar)
            .child(
                div()
                    .id("chat-list")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        list(self.list.clone(), move |ix, _, cx| {
                            view.update(cx, |this, cx| this.render_row(ix, cx))
                        })
                        .size_full()
                        .pt(px(if wide { 16. } else { 8. }))
                        .pb(px(4.)),
                    )
                    .children(jump),
            )
            .children(tasks)
            .children(stop)
            .children(self.render_editing(wide, cx))
            .child(
                div()
                    .w_full()
                    .when(wide, |d| d.max_w(px(COLUMN)).mx_auto().pb(px(8.)))
                    .child(self.render_input(busy, focused, window, cx)),
            )
            .children(preview)
    }
}

/// The subagent shown: what it was asked and whether it is done.
type Agent = (Value, ToolStatus);

impl ChatView {
    /// The conversation's rows as they are now, and what changed of them told to the list: the query of Find in Chat
    /// and how many items hold it, and the subagent shown.
    fn lay_out_rows(
        &mut self,
        busy: bool,
        classic: bool,
        cx: &mut Context<Self>,
    ) -> (Option<String>, usize, Option<Agent>) {
        let items = &self.session.read(cx).transcript.items;
        // How long each thinking block took, as seen here.
        let last_id = items.last().map(ChatItem::id);
        for item in items {
            if let ChatItem::Thinking { id, .. } = item {
                let live = busy && last_id == Some(id.as_str());
                match self.thinking.get_mut(id) {
                    None if live => {
                        self.thinking.insert(id.clone(), (Instant::now(), None));
                    }
                    Some((start, took @ None)) if !live => *took = Some(start.elapsed()),
                    _ => {}
                }
            }
        }
        // The subagent opened, if it is still there.
        let agent = self.agent.as_ref().and_then(|a| {
            items.iter().find_map(|i| match i {
                ChatItem::Tool {
                    id,
                    input,
                    status,
                    result,
                    ..
                } if id == a => Some((
                    (input.clone(), *status),
                    result.as_ref().is_some_and(|r| !r.is_empty()),
                )),
                _ => None,
            })
        });
        if self.agent.is_some() && agent.is_none() {
            self.show_agent(None, cx);
        }
        // Find in Chat: only what holds the query.
        let query = self
            .find
            .as_ref()
            .map(|f| f.read(cx).value().trim().to_lowercase())
            .filter(|q| !q.is_empty());
        let look: Vec<bool> = [
            "agentCards",
            "groupTools",
            "cards",
            "tasks",
            "thumbnails",
            "status",
            "highlightMcp",
        ]
        .iter()
        .map(|k| view_on(cx, &format!("chat.view.{k}")))
        .chain([classic])
        .collect();
        let s = self.session.read(cx);
        let items = &s.transcript.items;
        let (shown, found) = rows::of_items(
            items,
            &rows::Showing {
                agent: self.agent.as_deref(),
                agent_cards: look[0],
                grouping: look[1],
                kept_cards: look[2],
                query: query.as_deref(),
                open: &self.open,
                images: &s.transcript.images,
            },
        );
        let last = shown.last().and_then(|r| match r.kind {
            RowKind::Item { ix, .. } => items.get(ix),
            _ => None,
        });
        let streaming = matches!(
            last,
            Some(ChatItem::Text { .. } | ChatItem::Thinking { .. })
        );
        let ended = matches!(
            last,
            Some(ChatItem::Result { is_error, .. }) if *is_error || classic
        ) || matches!(last, Some(ChatItem::Notice { error: true, .. }));
        let mut rows = Vec::new();
        if let Some(((input, _), _)) = &agent
            && input.get("prompt").is_some_and(Value::is_string)
        {
            rows.push(Row::fixed(RowKind::Prompt));
        }
        if found == 0 && agent.is_none() {
            rows.push(Row::fixed(RowKind::Welcome));
        }
        rows.extend(shown);
        // After a turn: Retry sends the last message again. One cut off (Studio closed meanwhile) can go on.
        if agent.is_none() && query.is_none() && !busy {
            if s.cut_off() {
                rows.push(Row::fixed(RowKind::CutOff));
            } else if ended && self.last_sent(cx).is_some() {
                rows.push(Row::fixed(RowKind::Retry));
            }
        }
        let status = agent.as_ref().map(|a| a.0.1);
        // A finished subagent's answer to the chat.
        if status.is_some_and(|s| s != ToolStatus::Running) && agent.as_ref().is_some_and(|a| a.1) {
            rows.push(Row::fixed(RowKind::Report));
        }
        if status == Some(ToolStatus::Running)
            || (busy && agent.is_none() && (!streaming || !classic))
        {
            rows.push(Row::fixed(RowKind::Status));
        }
        let (gone, came, resized) = rows::changes(&self.rows, &rows);
        if !gone.is_empty() || came > 0 {
            self.list.splice(gone, came);
        }
        for ix in resized {
            self.list.remeasure_items(ix..ix + 1);
        }
        self.rows = rows;
        // Rows out of sight keep the height they had.
        if text::take_parsed(cx.entity_id(), cx) || self.look != look {
            self.list.remeasure_items(0..self.rows.len());
            self.look = look;
        }
        (query, found, agent.map(|a| a.0))
    }

    /// A row of the conversation, drawn when it comes into sight.
    fn render_row(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(kind) = self.rows.get(ix).map(|r| r.kind.clone()) else {
            return gpui_kit::Empty.into_any_element();
        };
        let mut set_in = false;
        let element = match kind {
            RowKind::Welcome => Some(self.render_welcome(cx)),
            RowKind::Status => Some(self.render_status(cx)),
            RowKind::CutOff => Some(self.render_cut_off(cx)),
            RowKind::Retry => self.render_retry(cx),
            RowKind::Prompt | RowKind::Report => {
                self.render_agent_text(kind == RowKind::Report, cx)
            }
            RowKind::Group(run) => {
                let items = &self.session.read(cx).transcript.items;
                let calls: Vec<(String, ToolStatus)> = run
                    .iter()
                    .filter_map(|n| match items.get(*n)? {
                        ChatItem::Tool { name, status, .. } => Some((name.clone(), *status)),
                        _ => None,
                    })
                    .collect();
                run.first()
                    .and_then(|n| items.get(*n))
                    .map(rows::group_key)
                    .map(|key| {
                        let open = self.open.contains(&key);
                        self.render_group(&key, &calls, open, cx)
                    })
            }
            RowKind::Item { ix, indented } => {
                set_in = indented;
                let item = self.session.read(cx).transcript.items.get(ix).cloned();
                item.and_then(|i| self.render_item(&i, cx))
            }
        };
        let Some(element) = element else {
            return gpui_kit::Empty.into_any_element();
        };
        let gap = if configuration::get_bool(cx, "chat.view.classic") {
            10.
        } else {
            8.
        };
        div()
            .w_full()
            .px(px(14.))
            .pb(px(gap))
            .child(
                div()
                    .w_full()
                    .when(self.wide, |d| d.max_w(px(COLUMN)).mx_auto())
                    .child(div().when(set_in, |d| d.ml(px(14.))).child(element)),
            )
            .into_any_element()
    }

    /// What the subagent shown was asked, or what it answered.
    fn render_agent_text(&self, report: bool, cx: &App) -> Option<AnyElement> {
        let agent = self.agent.as_ref()?;
        let items = &self.session.read(cx).transcript.items;
        let text = items.iter().find_map(|i| match i {
            ChatItem::Tool { id, result, .. } if report && id == agent => result.as_deref(),
            ChatItem::Tool { id, input, .. } if id == agent => input.get("prompt")?.as_str(),
            _ => None,
        })?;
        let (title, tint) = if report {
            ("REPORT", colour::done())
        } else {
            ("TASK", colour::label())
        };
        Some(
            div()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .when(!report, |d| d.bg(colour::panel()))
                .border_1()
                .border_color(colour::border())
                .child(
                    div()
                        .mb(px(4.))
                        .font_family(theme::MONO_FONT)
                        .text_size(px(10.5))
                        .text_color(tint)
                        .child(title),
                )
                .child(text::markdown(format!("agent-{title}-{agent}"), text))
                .into_any_element(),
        )
    }

    /// An empty chat: a greeting, and what one might begin with.
    fn render_welcome(&self, cx: &mut Context<Self>) -> AnyElement {
        const BEGIN: [(&str, &str); 4] = [
            (
                "Look at the running game",
                "Look at the running game and tell me what it is doing right now.",
            ),
            (
                "Explain this project",
                "Explain what this project does and how it is put together.",
            ),
            ("Find where a value is kept", "Find where the game keeps "),
            ("Write a cheat", "Write a cheat that "),
        ];
        let sign_in = match self.session.read(cx).engine(cx) {
            Engine::Claude => "Claude Code, with your own sign-in (claude auth login)",
            Engine::ChatGpt => "OpenAI's Codex CLI, with your own ChatGPT sign-in (codex login)",
            Engine::Gemini => "Gemini CLI, with the Gemini API key in Accounts, or its own sign-in",
        };
        let since_1970 = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let hour = (since_1970 + crate::platform::output::local_offset_seconds())
            .div_euclid(3600)
            .rem_euclid(24);
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .px(px(10.))
            .pt(px(if self.wide { 96. } else { 40. }))
            .pb(px(24.))
            .text_color(muted())
            .child(icon(icons::SPARKLE, px(32.)).text_color(colour::claude()))
            .child(
                div()
                    .text_size(px(if self.wide { 26. } else { 20. }))
                    .text_color(theme::foreground())
                    .child(look::greeting(hour)),
            )
            .child(div().text_center().child("How can I help you today?"))
            .child(
                div()
                    .mt(px(8.))
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap(px(8.))
                    .children(BEGIN.iter().map(|(label, text)| {
                        div()
                            .id(SharedString::from(format!("begin-{label}")))
                            .px(px(12.))
                            .py(px(6.))
                            .rounded(px(10.))
                            .border_1()
                            .border_color(theme::input_border())
                            .text_size(px(12.))
                            .text_color(theme::foreground())
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::list_hover()))
                            .child(*label)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.start_with(text, window, cx)
                            }))
                    })),
            )
            .child(
                div()
                    .mt(px(8.))
                    .text_center()
                    .text_size(px(11.))
                    .text_color(faint())
                    .child(sign_in),
            )
            .into_any_element()
    }

    fn render_retry(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (text, pictures) = self.last_sent(cx)?;
        Some(
            div()
                .flex()
                .justify_end()
                .text_size(px(11.))
                .text_color(muted())
                .child(
                    div()
                        .id("chat-retry")
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme::foreground()))
                        .child("Retry")
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.send_text(text.clone(), pictures.clone(), cx)
                        })),
                )
                .into_any_element(),
        )
    }

    /// Over the input while an earlier message is edited: what sending does, and a way out.
    fn render_editing(&self, wide: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.editing.as_ref()?;
        Some(
            div()
                .w_full()
                .when(wide, |d| d.max_w(px(COLUMN)).mx_auto())
                .child(
                    div()
                        .mx(px(10.))
                        .mt(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(8.))
                        .bg(colour::toolbar())
                        .border_1()
                        .border_color(colour::border())
                        .text_size(px(12.))
                        .child(icon(icons::GIT_BRANCH, px(14.)).text_color(colour::label()))
                        .child(div().flex_1().min_w_0().child(
                            "Sending begins a branch from this message. This chat stays as it is; files and the game do too.",
                        ))
                        .child(button("chat-edit-cancel", "Cancel", false).on_click(cx.listener(
                            |this, _: &ClickEvent, window, cx| {
                                this.editing = None;
                                this.attachments.clear();
                                this.input.update(cx, |s, cx| s.set_value("", window, cx));
                                cx.notify();
                            },
                        ))),
                )
                .into_any_element(),
        )
    }

    /// Under a chat whose last turn was cut off: Continue, or the message again when Claude had not begun.
    fn render_cut_off(&self, cx: &mut Context<Self>) -> AnyElement {
        let items = &self.session.read(cx).transcript.items;
        let begun = !matches!(items.last(), Some(ChatItem::User { .. }));
        let (label, text) = if begun {
            ("Continue", "This answer was cut off here.")
        } else {
            ("Send Again", "This was not answered yet.")
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(colour::running_bg())
            .border_1()
            .border_color(Rgba {
                a: 0.35,
                ..colour::current()
            })
            .text_size(px(12.))
            .child(icon(icons::HISTORY, px(14.)).text_color(colour::current()))
            .child(div().flex_1().child(text))
            .child(button("chat-continue", label, true).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    let (text, pictures) = match this.last_sent(cx) {
                        Some(last) if !begun => last,
                        _ => ("Continue from where you left off.".to_owned(), Vec::new()),
                    };
                    this.send_text(text, pictures, cx);
                },
            )))
            .into_any_element()
    }

    /// Finished tool calls in a row, folded: "Ran 5 tools · Read ×3 · ps2 ×2".
    fn render_group(
        &mut self,
        key: &str,
        run: &[(String, ToolStatus)],
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut counts: Vec<(String, usize, bool)> = Vec::new();
        let mut failed = 0;
        for (name, status) in run {
            if *status == ToolStatus::Error {
                failed += 1;
            }
            let (what, mcp) = match look::mcp_parts(name) {
                Some((server, _)) => (server.to_owned(), true),
                None => (name.clone(), false),
            };
            match counts.iter_mut().find(|c| c.0 == what && c.2 == mcp) {
                Some(c) => c.1 += 1,
                None => counts.push((what, 1, mcp)),
            }
        }
        let key = key.to_owned();
        div()
            .id(SharedString::from(key.clone()))
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(4.))
            .text_size(px(12.))
            .cursor_pointer()
            .hover(|s| s.bg(rgba(0xffffff0a)))
            .child(
                icon(
                    if open {
                        icons::CHEVRON_DOWN
                    } else {
                        icons::CHEVRON_RIGHT
                    },
                    px(13.),
                )
                .text_color(muted()),
            )
            .child(format!("Ran {} tools", run.len()))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .gap(px(8.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.))
                    .children(counts.into_iter().map(|(what, n, mcp)| {
                        let tint = if mcp {
                            look::server_colour(&what)
                        } else {
                            colour::mnemonic()
                        };
                        div().text_color(tint).child(format!("{what} ×{n}"))
                    })),
            )
            .when(failed > 0, |d| {
                d.child(
                    div()
                        .text_color(colour::error())
                        .child(format!("{failed} failed")),
                )
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle(&key, cx);
            }))
            .into_any_element()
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

/// What Claude wrote in the turn that a result ended, as markdown.
fn turn_text(items: &[ChatItem], result: &str) -> String {
    let end = items.iter().position(|i| i.id() == result).unwrap_or(0);
    let start = items[..end]
        .iter()
        .rposition(|i| {
            matches!(
                i,
                ChatItem::User { queued: false, .. } | ChatItem::Result { .. }
            )
        })
        .map_or(0, |n| n + 1);
    let said: Vec<&str> = items[start..end]
        .iter()
        .filter_map(|i| match i {
            ChatItem::Text {
                text, parent: None, ..
            } => Some(text.trim()),
            _ => None,
        })
        .collect();
    said.join("\n\n")
}

/// An item's words, for Find in Chat.
fn item_text(item: &ChatItem) -> String {
    match item {
        ChatItem::User { text, .. }
        | ChatItem::Text { text, .. }
        | ChatItem::Thinking { text, .. }
        | ChatItem::Notice { text, .. } => text.clone(),
        ChatItem::Tool {
            name,
            input,
            result,
            ..
        } => {
            format!("{name} {input} {}", result.as_deref().unwrap_or_default())
        }
        ChatItem::Permission {
            tool_name, input, ..
        } => format!("{tool_name} {input}"),
        ChatItem::Result { text, .. } => text.clone().unwrap_or_default(),
        ChatItem::Hook { name, output, .. } => {
            format!("{name} {}", output.as_deref().unwrap_or_default())
        }
        ChatItem::Other { value, .. } => value.to_string(),
    }
}

/// Flashes the window's taskbar button until it is brought forward (Claude finished while you were elsewhere).
#[cfg(windows)]
fn flash(window: &Window) {
    #[repr(C)]
    struct FlashInfo {
        size: u32,
        hwnd: isize,
        flags: u32,
        count: u32,
        timeout: u32,
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn FlashWindowEx(info: *const FlashInfo) -> i32;
    }
    const FLASHW_TRAY: u32 = 2;
    const FLASHW_TIMERNOFG: u32 = 12;
    let Some(hwnd) = crate::workbench::title_bar::hwnd(window) else {
        return;
    };
    let info = FlashInfo {
        size: std::mem::size_of::<FlashInfo>() as u32,
        hwnd,
        flags: FLASHW_TRAY | FLASHW_TIMERNOFG,
        count: 0,
        timeout: 0,
    };
    // SAFETY: a FLASHWINFO for this process's own window, read during the call.
    unsafe {
        FlashWindowEx(&info);
    }
}

#[cfg(not(windows))]
fn flash(_: &Window) {}

fn placeholder(engine: Engine) -> String {
    format!("Ask {}, / for commands, @ for files", engine.name())
}

/// The chat's view, made once.
fn render_view(window: &mut Window, cx: &mut App) -> AnyElement {
    session(cx);
    let view = match cx.global::<Chat>().view.clone() {
        Some(v) => v,
        None => {
            let v = cx.new(|cx| ChatView::new(false, window, cx));
            cx.global_mut::<Chat>().view = Some(v.clone());
            v
        }
    };
    view.into_any_element()
}

pub(super) fn register_settings(cx: &mut App) {
    let s = |key, kind, default, description| Setting::new(key, kind, default, description);
    configuration::register(
        cx,
        Section {
            parent: None,
            id: "chat",
            title: "Chat",
            order: 45,
            settings: vec![
                s(
                    engine::SETTING,
                    Kind::Enum(vec![
                        ("claude", Some("Claude, through Claude Code.")),
                        ("chatgpt", Some("ChatGPT, through OpenAI's Codex CLI.")),
                        ("gemini", Some("Gemini, through Gemini CLI.")),
                    ]),
                    json!("claude"),
                    "Who answers in the chat. Each runs as its own program on this machine, with your own sign-in: see Accounts.",
                )
                .order(0)
                .common(),
                s(
                    "chat.chatgpt.model",
                    Kind::String,
                    json!("default"),
                    "The model ChatGPT uses in the chat: one Codex offers. default is Codex's own choice (its config.toml).",
                )
.example("gpt-5-codex")
                .order(6),
                s(
                    "chat.chatgpt.effort",
                    Kind::String,
                    json!("default"),
                    "How hard ChatGPT thinks before answering: a level its model takes (low, medium, high). default is the model's own.",
                )
.example("medium")
                .order(7),
                s(
                    "chat.chatgpt.path",
                    Kind::String,
                    json!(""),
                    "Path to OpenAI's Codex CLI (codex.exe). Empty finds it on PATH or where npm puts it.",
                )
.example(r#"C:\Tools\codex\codex.exe"#)
                .browse(crate::platform::configuration::Browse::File)
                .order(8),
                s(
                    "chat.gemini.model",
                    Kind::String,
                    json!("default"),
                    "The model Gemini uses in the chat: one Gemini CLI offers. default is Gemini CLI's own choice.",
                )
.example("gemini-2.5-pro")
                .order(9),
                s(
                    "chat.gemini.path",
                    Kind::String,
                    json!(""),
                    "Path to Gemini CLI (gemini.cmd or its gemini.js). Empty finds it on PATH or where npm puts it.",
                )
.example(r#"C:\Tools\npm\gemini.cmd"#)
                .browse(crate::platform::configuration::Browse::File)
                .order(9),
                s(
                    "chat.claude.account",
                    Kind::String,
                    json!("subscription"),
                    "Which account the chat uses: \"subscription\" (Claude Code's own sign-in), \"claude:<id>\" (a Claude account added in Accounts, each with its own sign-in) or \"apiKey\" (the Anthropic API key, billed per token). Pick and manage them in Accounts.",
                )
.example("subscription")
                .order(1)
                .common(),
                s(
                    "chat.claude.model",
                    Kind::String,
                    json!("default"),
                    "The model the chat uses: one Claude Code offers (opus, sonnet, haiku) or a full model name. default is Claude Code's own choice for your account.",
                )
.example("sonnet")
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
                        ("auto", Some("Claude Code decides which actions are safe to run without asking. ChatGPT works in Codex's sandbox (the open folder, no network) and asks to go beyond it. Gemini does as with acceptEdits.")),
                        ("plan", Some("Only read and plan; change nothing.")),
                    ]),
                    json!("ask"),
                    "What the chat may do without asking, whoever answers.",
                )
                .order(4),
                s(
                    "chat.claude.path",
                    Kind::String,
                    json!(""),
                    "Path to the Claude Code executable (claude.exe). Empty finds it on PATH or where its installers put it.",
                )
.example(r#"C:\Tools\claude\claude.exe"#)
                .browse(crate::platform::configuration::Browse::File)
                .order(5),
                s(
                    "chat.disabledMcpServers",
                    Kind::Json,
                    json!([]),
                    "MCP servers kept out of the chat, by name: their tools are not sent, which saves tokens. Code Designer Studio's own (studio) is not started at all. Servers set up in Codex or Gemini CLI themselves are switched off there.",
                )
.example(r#"["my-server"]"#)
                .order(6),
                s(
                    "chat.view.classic",
                    Kind::Boolean,
                    json!(false),
                    "Classic view: the plain chat, without any of the extras below (status, task list, subagent cards, grouped tools, MCP highlighting, thumbnails, Claude-style footers).",
                )
                .order(10)
                .common(),
                s(
                    "chat.view.status",
                    Kind::Boolean,
                    json!(true),
                    "While it works, show its animated status: a spinner, a shimmering word, the time and what is running; thinking shows how long it took.",
                )
                .order(11),
                s(
                    "chat.studioContext",
                    Kind::Boolean,
                    json!(true),
                    "Tell the assistant with each message what Studio has: the game, where the emulator is paused (and the function), and the editor in front with what is selected.",
                )
                .order(20),
                s(
                    "chat.view.tasks",
                    Kind::Boolean,
                    json!(true),
                    "Pin the task list above the input, with its progress (it can be folded or closed there).",
                )
                .order(12),
                s(
                    "chat.view.agentCards",
                    Kind::Boolean,
                    json!(true),
                    "Show each subagent as a card with what it is doing; a click opens its own conversation. Off: their steps appear inline in the chat. Every agent's steps are also written to Output, Claude Agents.",
                )
                .order(13),
                s(
                    "chat.view.groupTools",
                    Kind::Boolean,
                    json!(true),
                    "Fold three or more finished tool calls in a row to one line (\"Ran 5 tools\"); a click opens them.",
                )
                .order(14),
                s(
                    "chat.view.highlightMcp",
                    Kind::Boolean,
                    json!(true),
                    "Pick out MCP tool calls: the server as a coloured badge, the tool and its arguments coloured as Disassembly colours operands.",
                )
                .order(15),
                s(
                    "chat.view.cards",
                    Kind::Boolean,
                    json!(true),
                    "Show what Studio's tools did as cards: code listings, memory, cheats (with Apply and Stop) and labels. Off: one line each, as other tools.",
                )
                .order(17),
                s(
                    "chat.view.stops",
                    Kind::Boolean,
                    json!(true),
                    "Show a card above the input when the game stops at a breakpoint, watchpoint or exception: the code there, its registers, and a button to ask why.",
                )
                .order(18),
                s(
                    "chat.view.thumbnails",
                    Kind::Boolean,
                    json!(true),
                    "Show pictures (attached, or returned by tools) as thumbnails; a click shows one large. Off: a count of them.",
                )
                .order(16),
            ],
        },
    );
}

/// What Claude Code offers for this account and folder: models, agents, commands and skills.
fn capabilities(cx: &App) -> Option<serde_json::Value> {
    claude_info::answer(Engine::Claude, cx)
}

/// The running chat's own answer to `initialize`, when this engine gave it.
fn session_capabilities(engine: Engine, cx: &App) -> Option<serde_json::Value> {
    cx.try_global::<Chat>()?
        .session
        .read(cx)
        .capabilities
        .clone()
        // Claude Code does not name itself.
        .filter(|c| Engine::from_id(c["engine"].as_str().unwrap_or_default()) == engine)
}

pub fn activate(cx: &mut App) {
    code_actions::activate(cx);
    crate::platform::ai_tools::register_context(cx, code_actions::editor_context);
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
                "workbench.action.chat.openInEditor",
                icons::LINK_EXTERNAL,
                "Open Chat in Editor",
            )
            .action(
                "workbench.action.chat.history",
                icons::HISTORY,
                "Show Chats...",
            )
            .action(
                "workbench.action.chat.manage",
                icons::LAYERS,
                "Manage Chats",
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
    contributions::register_editor_type(cx, manager::CHATS_PAGE, |_, window, cx| {
        manager::create(window, cx)
    });
    contributions::register_editor_type(cx, tab::CHAT_TAB, |_, window, cx| tab::create(window, cx));
    accounts::protect_saved(cx);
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
    crate::platform::activity::register_ai_source(cx, is_busy);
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
                "workbench.action.chat.manage",
                "Manage Chats",
                |window, cx| {
                    crate::workbench::editors::open_editor(manager::input(), true, window, cx);
                },
            )
            .category("Chat"),
            &[],
        ),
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
            Command::new(
                "workbench.action.chat.openInEditor",
                "Open Chat in Editor",
                |window, cx| {
                    // The chat moves: the side bar that held it closes.
                    if chat_in_side_bar(cx) {
                        workbench::update(cx, |wb, cx| {
                            wb.auxiliary_bar_visible = false;
                            wb.save_layout();
                            cx.notify();
                        });
                    }
                    workbench::editors::open_editor(tab::input(), true, window, cx);
                },
            )
            .category("Chat"),
            &[],
        ),
        (
            Command::new(
                "workbench.action.chat.openInSidebar",
                "Open Chat in Side Bar",
                |window, cx| {
                    let tabs: Vec<(usize, usize)> = workbench::read(cx, |wb, _| {
                        wb.groups
                            .iter()
                            .enumerate()
                            .flat_map(|(g, group)| {
                                group
                                    .editors
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, e)| e.input.type_id == tab::CHAT_TAB)
                                    .map(move |(ix, _)| (g, ix))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                    // Last first, so the positions before hold.
                    for (g, ix) in tabs.into_iter().rev() {
                        workbench::editors::close_editor(g, ix, window, cx);
                    }
                    show(window, cx);
                },
            )
            .category("Chat"),
            &[],
        ),
        (
            // As VS Code's: given a message (another feature's prompt), a new chat sends it.
            Command::with_arg(
                "workbench.action.chat.open",
                "Open Chat",
                |query, window, cx| {
                    if let Some(query) = query.filter(|q| !q.trim().is_empty()) {
                        if session(cx).read(cx).busy {
                            show(window, cx);
                            code_actions::put_in_input(&query, window, cx);
                            return;
                        }
                        open(session::new_id(), cx);
                        show(window, cx);
                        let options = options(cx);
                        session(cx).update(cx, |s, cx| {
                            s.send(query.to_string(), Vec::new(), options, cx)
                        });
                        return;
                    }
                    if tab::is_open(cx) {
                        show(window, cx);
                    } else if chat_in_side_bar(cx) {
                        workbench::update(cx, |wb, cx| {
                            wb.auxiliary_bar_visible = false;
                            wb.save_layout();
                            cx.notify();
                        });
                    } else {
                        show(window, cx);
                    }
                },
            )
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
                "workbench.action.chat.manageAllowed",
                "Always Allowed in This Project...",
                manage_allowed,
            )
            .category("Chat"),
            &[],
        ),
        (
            Command::new(
                "workbench.action.chat.trustFolderForGemini",
                "Trust This Folder for Gemini...",
                |window, cx| {
                    let folder = crate::contrib::files::folder(cx).unwrap_or_else(session::home);
                    trust_for_gemini(folder, window, cx)
                },
            )
            .category("Chat"),
            &[],
        ),
        (
            Command::with_arg(
                "workbench.action.chat.askAgain",
                "Ask Again",
                |key, _, cx| {
                    if let (Some(key), Some(project)) = (key, allowed_project(cx)) {
                        allowed::remove(&key, &project);
                    }
                },
            )
            .category("Chat")
            .hidden(),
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
                            keys: Some(
                                if is_working(&c.id, cx) {
                                    "working".to_owned()
                                } else {
                                    when(c.updated)
                                }
                                .into(),
                            ),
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
            Command::new(
                "workbench.action.chat.continueSession",
                "Continue a Claude Code Session...",
                |window, cx| {
                    let config = accounts::config_dir(&accounts::chat_auth(cx));
                    let known: Vec<String> = session::list_chats()
                        .into_iter()
                        .filter_map(|c| c.session_id)
                        .collect();
                    let items = resume::cli_sessions(&config, &known, 100)
                        .into_iter()
                        .map(|c| {
                            let folder = c.folder.file_name().unwrap_or(c.folder.as_os_str());
                            QuickPickItem {
                                label: format!("{} · {}", c.title, folder.to_string_lossy()).into(),
                                keys: Some(when(c.updated).into()),
                                keywords: Vec::new(),
                                run: RunCommand::with_arg(
                                    "workbench.action.chat.openSession",
                                    c.id,
                                ),
                            }
                        })
                        .collect::<Vec<_>>();
                    let placeholder = if items.is_empty() {
                        "No Claude Code sessions that are not chats here already"
                    } else {
                        "Select a session begun in a terminal or another program"
                    };
                    quick_input::show(placeholder, items, window, cx);
                },
            )
            .category("Chat"),
            &[],
        ),
        (
            Command::with_arg(
                "workbench.action.chat.openSession",
                "Continue a Claude Code Session",
                |arg, window, cx| {
                    let config = accounts::config_dir(&accounts::chat_auth(cx));
                    let Some(chat) = arg.and_then(|id| {
                        let from = resume::cli_session(&config, &id)?;
                        ChatSession::from_cli(session::new_id(), &config, &from)
                    }) else {
                        crate::platform::notifications::info(cx, "That session cannot be read.");
                        return;
                    };
                    // Only Claude Code can go on with it.
                    configuration::update(cx, engine::SETTING, json!(Engine::Claude.id()));
                    let chat = cx.new(|_| chat);
                    open_session(chat, cx);
                    show(window, cx);
                },
            )
            .category("Chat")
            .hidden(),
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
                    delete(&id, cx);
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

#[cfg(test)]
mod tests {
    #[test]
    fn previews_a_markdown_line_as_plain_text() {
        assert_eq!(
            super::plain_line("  Found **two callers**; at `0x100`."),
            "Found two callers; at 0x100."
        );
        assert_eq!(super::plain_line("## Callers"), "Callers");
        assert_eq!(super::plain_line("- one"), "one");
    }
}
