//! Accounts (`web/src/contrib/accounts`, `server/src/chat/accounts.ts`, `claudeAccounts.ts`): the logins the chat can
//! use, as one screen. Claude subscriptions (Claude Code's own sign-in and added accounts, each signed in on its own
//! in a configuration folder of its own), an Anthropic API key, a GitHub token for private emulator releases, and
//! whether OpenAI's Codex CLI is there. Kept where the web build keeps them (`%APPDATA%\CodeDesignerStudio\
//! accounts.json`, `claude-accounts\<id>`), so both builds see the same accounts, except for the key and the token: those are
//! encrypted for the Windows user (`base::secret`), which the web build cannot read. Secrets are only shown masked.

use std::{
    path::{Path, PathBuf},
    process::Command,
};

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, PromptLevel, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window,
    component::input::{Input, InputEvent, InputState},
    div,
    prelude::FluentBuilder,
    px, rgb,
};
use serde_json::{Value, json};

use super::session::find_claude_cli;
use crate::{
    base::{
        icons::{self, Glyph, icon},
        secret,
    },
    platform::{configuration, dialogs, output},
    theme,
    workbench::quick_input,
};

pub const ACCOUNTS: &str = "workbench.accounts";

fn data_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("CodeDesignerStudio")
}

fn accounts_file() -> PathBuf {
    data_dir().join("accounts.json")
}

/// An added account's configuration folder (its own sign-in and chat sessions).
pub fn account_dir(id: &str) -> PathBuf {
    data_dir().join("claude-accounts").join(id)
}

/// What accounts.json holds (nothing when there is none). A file that cannot be read is an error, not an empty one:
/// saving over it would lose the keys and accounts in it.
fn load() -> Result<Value, String> {
    read_accounts(&accounts_file())
}

fn read_accounts(file: &Path) -> Result<Value, String> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(json!({})),
        Err(e) => return Err(format!("{} could not be read: {e}", file.display())),
    };
    match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
        Ok(data) if data.is_object() => Ok(data),
        Ok(_) => Err(damaged(file, "it is not a JSON object")),
        Err(e) => Err(damaged(file, &e.to_string())),
    }
}

fn damaged(file: &Path, why: &str) -> String {
    format!(
        "{} is damaged ({why}). It was left as it is: repair it, or delete it to start again.",
        file.display()
    )
}

fn save(data: &Value) -> std::io::Result<()> {
    let empty = SECRETS
        .iter()
        .all(|f| data.get(f).is_none() && data.get(protected(f)).is_none())
        && data
            .get("claudeAccounts")
            .and_then(Value::as_array)
            .is_none_or(|a| a.is_empty());
    if empty {
        return match std::fs::remove_file(accounts_file()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    std::fs::create_dir_all(data_dir())?;
    crate::base::safe_file::write(&accounts_file(), data.to_string().as_bytes())
}

const API_KEY: &str = "anthropicApiKey";
/// Saved by older builds and the web build; Studio itself does not use it.
const GITHUB_TOKEN: &str = "githubToken";
const SECRETS: [&str; 2] = [API_KEY, GITHUB_TOKEN];

/// The field a secret is kept in once encrypted.
fn protected(field: &str) -> String {
    format!("{field}Protected")
}

/// A secret as the file has it.
#[derive(Clone, Debug, PartialEq)]
enum Secret {
    Missing,
    /// Encrypted for another user or machine, or damaged.
    Unreadable,
    Is(String),
}

fn secret_in(data: &Value, field: &str) -> Secret {
    if let Some(kept) = data.get(protected(field)).and_then(Value::as_str) {
        return secret::unprotect(kept).map_or(Secret::Unreadable, Secret::Is);
    }
    // As older builds and the web build wrote it.
    match data.get(field).and_then(Value::as_str) {
        Some(plain) => Secret::Is(plain.to_owned()),
        None => Secret::Missing,
    }
}

/// Puts a secret in, encrypted; as it is only where the system cannot encrypt.
fn put_secret(data: &mut Value, field: &str, value: Option<&str>) {
    let Some(o) = data.as_object_mut() else {
        return;
    };
    o.remove(field);
    o.remove(&protected(field));
    if let Some(value) = value {
        match secret::protect(value) {
            Some(kept) => o.insert(protected(field), Value::String(kept)),
            None => o.insert(field.to_owned(), Value::String(value.to_owned())),
        };
    }
}

/// Encrypts the secrets still in plain text; whether anything changed.
fn protect_plain(data: &mut Value) -> bool {
    let mut changed = false;
    for field in SECRETS {
        if data.get(protected(field)).is_none()
            && let Some(plain) = data.get(field).and_then(Value::as_str).map(str::to_owned)
        {
            put_secret(data, field, Some(&plain));
            changed |= data.get(field).is_none();
        }
    }
    changed
}

/// Encrypts what an older build left in accounts.json in plain text.
pub fn protect_saved(cx: &mut App) {
    let mut data = match load() {
        Ok(data) => data,
        Err(e) => return output::log(cx, format!("[error] {e}")),
    };
    if protect_plain(&mut data)
        && let Err(e) = save(&data)
    {
        output::log(
            cx,
            format!("The saved keys could not be encrypted in accounts.json: {e}"),
        );
    }
}

/// `sk-ant-api03-…abcd`: enough to recognise the key, not to use it.
pub fn mask(key: &str) -> String {
    if key.chars().count() <= 16 {
        "••••".into()
    } else {
        let head: String = key.chars().take(10).collect();
        let tail: String = key
            .chars()
            .rev()
            .take(4)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        format!("{head}…{tail}")
    }
}

/// A kept secret as the page shows it.
fn shown(secret: Secret) -> Option<String> {
    match secret {
        Secret::Missing => None,
        Secret::Unreadable => Some("cannot be read: enter it again".into()),
        Secret::Is(key) => Some(mask(&key)),
    }
}

pub fn is_plausible_anthropic_key(key: &str) -> bool {
    let k = key.trim();
    k.strip_prefix("sk-ant-").is_some_and(|rest| {
        rest.len() >= 20
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    })
}

fn set_secret(field: &str, value: Option<&str>) -> Result<(), String> {
    let mut data = load()?;
    put_secret(&mut data, field, value.map(str::trim));
    save(&data).map_err(|e| format!("accounts.json could not be saved: {e}"))
}

#[derive(Clone, Debug, PartialEq)]
pub struct AddedAccount {
    pub id: String,
    pub label: String,
}

pub fn added_accounts() -> Vec<AddedAccount> {
    added_in(&load().unwrap_or_default())
}

fn added_in(data: &Value) -> Vec<AddedAccount> {
    data.get("claudeAccounts")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    Some(AddedAccount {
                        id: x.get("id")?.as_str()?.to_owned(),
                        label: x
                            .get("label")
                            .and_then(Value::as_str)
                            .unwrap_or("Claude")
                            .to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn set_added(accounts: &[AddedAccount]) -> std::io::Result<()> {
    let mut data = load().map_err(std::io::Error::other)?;
    data["claudeAccounts"] = Value::Array(
        accounts
            .iter()
            .map(|a| json!({ "id": a.id, "label": a.label }))
            .collect(),
    );
    save(&data)
}

/// How the chat signs in, from `chat.claude.account`: Claude Code's own sign-in, an added account's folder, or the
/// API key.
#[derive(Clone, Debug, PartialEq)]
pub enum Auth {
    Subscription(Option<PathBuf>),
    ApiKey(String),
}

pub fn chat_auth(cx: &App) -> Result<Auth, String> {
    let chosen = configuration::get_string(cx, "chat.claude.account").to_string();
    if chosen == "apiKey" {
        return match secret_in(&load()?, API_KEY) {
            Secret::Is(key) => Ok(Auth::ApiKey(key)),
            Secret::Missing => Err("No Anthropic API key is set. Add one in Accounts, or switch the chat to your Claude subscription.".into()),
            Secret::Unreadable => Err("The saved Anthropic API key cannot be read (it was saved by another Windows user or on another PC). Enter it again in Accounts.".into()),
        };
    }
    if let Some(id) = chosen.strip_prefix("claude:")
        && added_accounts().iter().any(|a| a.id == id)
    {
        return Ok(Auth::Subscription(Some(account_dir(id))));
    }
    Ok(Auth::Subscription(None))
}

/// The configuration folder a sign-in uses, where Claude Code keeps its conversations.
pub fn config_dir(auth: &Result<Auth, String>) -> PathBuf {
    match auth {
        Ok(Auth::Subscription(Some(dir))) => dir.clone(),
        _ => default_config_dir(),
    }
}

/// The default account's folder: `CLAUDE_CONFIG_DIR`, else `~/.claude`.
fn default_config_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("USERPROFILE")
                .map(PathBuf::from)
                .unwrap_or_default()
                .join(".claude")
        })
}

/// A new account's folder shares the default one's agents, skills, commands and plugins (junctions) and starts
/// with a copy of its settings.json and CLAUDE.md.
fn share_defaults(dir: &Path) {
    let from = default_config_dir();
    let _ = std::fs::create_dir_all(dir);
    for name in ["agents", "skills", "commands", "plugins"] {
        let (source, target) = (from.join(name), dir.join(name));
        if source.exists() && !target.exists() {
            let _ = hidden(
                Command::new("cmd")
                    .args(["/d", "/c", "mklink", "/J"])
                    .arg(&target)
                    .arg(&source),
            )
            .output();
        }
    }
    for name in ["settings.json", "CLAUDE.md"] {
        let (source, target) = (from.join(name), dir.join(name));
        if source.exists() && !target.exists() {
            let _ = std::fs::copy(source, target);
        }
    }
}

fn hidden(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command
}

pub fn add_account(label: &str) -> Result<AddedAccount, String> {
    let name: String = label.trim().chars().take(60).collect();
    if name.is_empty() {
        return Err("Name the account (your second subscription's email, or \"Work\").".into());
    }
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let id = format!(
        "{:08x}",
        (nanos as u64 ^ (std::process::id() as u64) << 16) as u32
    );
    share_defaults(&account_dir(&id));
    let account = AddedAccount { id, label: name };
    let mut all = added_accounts();
    all.push(account.clone());
    set_added(&all).map_err(|e| format!("accounts.json could not be saved: {e}"))?;
    Ok(account)
}

fn rename_account(id: &str, label: &str) {
    let mut all = added_accounts();
    if let Some(a) = all.iter_mut().find(|a| a.id == id) {
        a.label = label.trim().chars().take(60).collect();
    }
    let _ = set_added(&all);
}

/// Forgets an account and deletes its folder; the shared folders are junctions, removed without what they point at.
fn remove_account(id: &str) {
    if id.len() != 8 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
        return;
    }
    let _ = set_added(
        &added_accounts()
            .into_iter()
            .filter(|a| a.id != id)
            .collect::<Vec<_>>(),
    );
    let dir = account_dir(id);
    for name in ["agents", "skills", "commands", "plugins"] {
        // A junction is removed as an empty folder is (remove_dir does not follow it).
        let _ = std::fs::remove_dir(dir.join(name));
    }
    let _ = std::fs::remove_dir_all(dir);
}

/// Claude Code's install and an account's sign-in, as `claude auth status --json` reports it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClaudeStatus {
    pub installed: bool,
    pub path: Option<PathBuf>,
    pub version: Option<String>,
    pub logged_in: bool,
    pub auth_method: Option<String>,
    pub account: Option<String>,
    pub subscription: Option<String>,
}

fn claude_command(path: &Path, config_dir: Option<&Path>) -> Command {
    let mut c = Command::new(path);
    if let Some(dir) = config_dir {
        c.env("CLAUDE_CONFIG_DIR", dir);
    }
    hidden(&mut c);
    c
}

pub fn claude_status(explicit: Option<&Path>, config_dir: Option<&Path>) -> ClaudeStatus {
    let Some(path) = find_claude_cli(explicit) else {
        return ClaudeStatus::default();
    };
    let version = claude_command(&path, None)
        .arg("--version")
        .output()
        .ok()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .filter(|v| !v.is_empty());
    let status: Value = claude_command(&path, config_dir)
        .args(["auth", "status", "--json"])
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or_default();
    let s = |k: &str| {
        status
            .get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
    };
    ClaudeStatus {
        installed: true,
        path: Some(path),
        version,
        logged_in: status
            .get("loggedIn")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        auth_method: s("authMethod"),
        account: s("email")
            .or_else(|| s("emailAddress"))
            .or_else(|| s("orgName"))
            .or_else(|| s("organizationName")),
        subscription: s("subscriptionType").or_else(|| s("subscription")),
    }
}

/// `claude auth login` in a console window of its own, so the sign-in survives this window.
fn login_window(path: &Path, config_dir: Option<&Path>, email: Option<&str>) -> bool {
    let mut c = Command::new(std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into()));
    let mut line = format!(
        "/d /c start \"Claude Code sign-in\" \"{}\" auth login",
        path.display()
    );
    if let Some(e) = email.filter(|e| {
        e.contains('@')
            && !e.contains(char::is_whitespace)
            && !e.contains(['"', '<', '>', '|', '&', '^', '%'])
    }) {
        line.push_str(&format!(" --email {e}"));
    }
    // cmd reads its own command line: Rust's quoting (\") would split start's title, and start would run its
    // second word ("Code", VS Code) instead of Claude Code.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.raw_arg(line);
    }
    #[cfg(not(windows))]
    c.arg(line);
    if let Some(dir) = config_dir {
        c.env("CLAUDE_CONFIG_DIR", dir);
    }
    hidden(&mut c);
    c.spawn().is_ok()
}

fn logout(path: &Path, config_dir: Option<&Path>) -> bool {
    claude_command(path, config_dir)
        .args(["auth", "logout"])
        .output()
        .is_ok_and(|o| o.status.success())
}

fn on_path(exe: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p).any(|d| {
            ["exe", "cmd", "bat"]
                .iter()
                .any(|x| d.join(format!("{exe}.{x}")).exists())
        })
    })
}

// ── The screen ──────────────────────────────────────────────────────────────

/// What the screen shows, read on a background thread (the CLI calls take a moment).
#[derive(Clone, Default)]
struct Snapshot {
    claude: ClaudeStatus,
    added: Vec<(AddedAccount, ClaudeStatus)>,
    key: Option<String>,
    github: Option<String>,
    codex: bool,
    /// accounts.json could not be read.
    unreadable: Option<String>,
}

fn read_snapshot(explicit: Option<PathBuf>) -> Snapshot {
    let added = added_accounts()
        .into_iter()
        .map(|a| {
            let status = claude_status(explicit.as_deref(), Some(&account_dir(&a.id)));
            (a, status)
        })
        .collect();
    let (data, unreadable) = match load() {
        Ok(data) => (data, None),
        Err(e) => (Value::Null, Some(e)),
    };
    Snapshot {
        claude: claude_status(explicit.as_deref(), None),
        added,
        key: shown(secret_in(&data, API_KEY)),
        github: shown(secret_in(&data, GITHUB_TOKEN)),
        codex: on_path("codex"),
        unreadable,
    }
}

pub struct AccountsEditor {
    focus: FocusHandle,
    snapshot: Option<Snapshot>,
    loading: bool,
    key_input: Entity<InputState>,
    problem: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl AccountsEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let key_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("sk-ant-…")
                .masked(true)
        });
        let subscriptions = vec![
            cx.subscribe_in(&key_input, window, |this, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    this.save_key(window, cx);
                }
            }),
            // Coming back to the window after signing in elsewhere: look again.
            cx.observe_window_activation(window, |this, window, cx| {
                if window.is_window_active() {
                    this.refresh(cx);
                }
            }),
        ];
        let mut editor = Self {
            focus: cx.focus_handle(),
            snapshot: None,
            loading: false,
            key_input,
            problem: None,
            _subscriptions: subscriptions,
        };
        editor.refresh(cx);
        editor
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        self.loading = true;
        let path = configuration::get_string(cx, "chat.claude.path").to_string();
        let explicit = (!path.is_empty()).then(|| PathBuf::from(path));
        let task = cx
            .background_executor()
            .spawn(async move { read_snapshot(explicit) });
        cx.spawn(async move |this, cx| {
            let snapshot = task.await;
            let _ = this.update(cx, |this, cx| {
                this.snapshot = Some(snapshot);
                this.loading = false;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let key = self.key_input.read(cx).value().trim().to_string();
        if key.is_empty() {
            return;
        }
        if !is_plausible_anthropic_key(&key) {
            self.problem = Some("That does not look like an Anthropic API key (sk-ant-…).".into());
            cx.notify();
            return;
        }
        if let Err(e) = set_secret(API_KEY, Some(&key)) {
            self.problem = Some(e);
            cx.notify();
            return;
        }
        self.key_input
            .update(cx, |s, cx| s.set_value("", window, cx));
        self.problem = None;
        output::log(cx, "The Anthropic API key is saved on this machine.");
        self.refresh(cx);
    }

    fn explicit(cx: &App) -> Option<PathBuf> {
        let path = configuration::get_string(cx, "chat.claude.path").to_string();
        (!path.is_empty()).then(|| PathBuf::from(path))
    }

    /// Signs an account in: Claude Code's sign-in in its own window, with the email to pre-fill.
    fn sign_in(id: Option<String>, window: &mut Window, cx: &mut App) {
        quick_input::prompt(
            "Sign in to Claude: the account's email (optional: fills in the sign-in page), then Enter",
            move |email, _, cx| {
                let Some(path) = find_claude_cli(Self::explicit(cx).as_deref()) else {
                    return;
                };
                let dir = id.as_deref().map(account_dir);
                let email = email.trim().to_owned();
                if login_window(
                    &path,
                    dir.as_deref(),
                    (!email.is_empty()).then_some(email.as_str()),
                ) {
                    output::log(
                        cx,
                        "Claude Code opens the sign-in page in your browser. If the browser is signed in to a different Claude \
                         account, copy the link from the Claude Code window into a private window (or a browser profile signed \
                         in to this account) and approve it there. Then come back here: Accounts checks again.",
                    );
                } else {
                    output::log(cx, "[error] Claude Code's sign-in could not be started.");
                }
            },
            window,
            cx,
        );
    }

    fn sign_out(id: Option<String>, label: String, window: &mut Window, cx: &mut Context<Self>) {
        let detail = if id.is_some() {
            "Only this account signs out."
        } else {
            "Claude Code in your terminals signs out too."
        };
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Sign out of {label}?"),
            Some(detail),
            &["Sign Out", "Cancel"],
        );
        let explicit = Self::explicit(cx);
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let dir = id.as_deref().map(account_dir);
            let done = cx
                .background_executor()
                .spawn(async move {
                    find_claude_cli(explicit.as_deref()).is_some_and(|p| logout(&p, dir.as_deref()))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !done {
                    this.problem = Some(format!("{label} could not be signed out."));
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn add(weak: WeakEntity<Self>, window: &mut Window, cx: &mut App) {
        quick_input::prompt(
            "Add a Claude account: a name for it (its email, or \"Work\")",
            move |label, _, cx| {
                match add_account(&label) {
                    Ok(a) => output::log(
                        cx,
                        format!(
                            "Added \"{}\". Sign it in, then pick it for the chat.",
                            a.label
                        ),
                    ),
                    Err(e) => output::log(cx, format!("[error] {e}")),
                }
                let _ = weak.update(cx, |this, cx| this.refresh(cx));
            },
            window,
            cx,
        );
    }

    fn remove(account: AddedAccount, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Remove \"{}\"?", account.label),
            Some(
                "It is signed out and its folder (its sign-in and chat sessions) is deleted. Your agents, skills and the other accounts are kept.",
            ),
            &["Remove", "Cancel"],
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                remove_account(&account.id);
                if configuration::get_string(cx, "chat.claude.account")
                    == format!("claude:{}", account.id).as_str()
                {
                    configuration::update(cx, "chat.claude.account", json!("subscription"));
                }
                this.refresh(cx);
            });
        })
        .detach();
    }

    fn remove_secret(
        field: &'static str,
        what: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Remove the {what}?"),
            Some("It is deleted from this machine."),
            &["Remove", "Cancel"],
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = set_secret(field, None) {
                    this.problem = Some(e);
                    cx.notify();
                    return;
                }
                if field == API_KEY
                    && configuration::get_string(cx, "chat.claude.account") == "apiKey"
                {
                    configuration::update(cx, "chat.claude.account", json!("subscription"));
                }
                this.refresh(cx);
            });
        })
        .detach();
    }
}

impl Focusable for AccountsEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

// ── Pieces shared with the MCP Servers screen ───────────────────────────────

pub fn page(
    id: &'static str,
    title: &'static str,
    intro: &'static str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .size_full()
        .overflow_y_scroll()
        .bg(theme::editor_bg())
        .child(
            div()
                .max_w(px(760.))
                .mx_auto()
                .px(px(32.))
                .pt(px(32.))
                .child(div().text_size(px(26.)).child(title))
                .child(
                    div()
                        .mt(px(4.))
                        .mb(px(24.))
                        .text_color(theme::description_foreground())
                        .child(intro),
                ),
        )
}

pub fn card(glyph: Glyph, title: &'static str) -> gpui_kit::Div {
    div()
        .relative()
        .border_1()
        .border_color(theme::widget_border())
        .rounded(px(8.))
        .px(px(18.))
        .py(px(16.))
        .mb(px(16.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon(glyph, px(18.)).text_color(theme::foreground()))
                .child(
                    div()
                        .flex_1()
                        .text_size(px(15.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(title),
                ),
        )
}

pub fn button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    primary: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(gpui_kit::ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(11.))
        .py(px(4.))
        .rounded(px(2.))
        .cursor_pointer()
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
        .child(label.into())
}

pub fn muted(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .text_color(theme::description_foreground())
        .child(text.into())
}

pub fn mono(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .px(px(8.))
        .py(px(3.))
        .rounded(px(4.))
        .bg(theme::input_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(12.5))
        .child(text.into())
}

/// A radio choice: the chat uses this account.
fn use_for(id: &'static str, value: String, label: String, cx: &App) -> AnyElement {
    let active = configuration::get_string(cx, "chat.claude.account") == value.as_str();
    div()
        .id(SharedString::from(format!("use-{id}-{value}")))
        .flex()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .text_color(if active {
            theme::foreground()
        } else {
            theme::description_foreground()
        })
        .child(
            div()
                .size(px(14.))
                .rounded_full()
                .border_1()
                .border_color(if active {
                    theme::focus_border()
                } else {
                    theme::input_border()
                })
                .flex()
                .items_center()
                .justify_center()
                .when(active, |d| {
                    d.child(div().size(px(7.)).rounded_full().bg(theme::focus_border()))
                }),
        )
        .child(if active {
            format!("The chat uses {label}")
        } else {
            format!("Use {label} for the chat")
        })
        .on_click(move |_, _, cx| configuration::update(cx, "chat.claude.account", json!(value)))
        .into_any_element()
}

impl AccountsEditor {
    fn claude_account(
        &self,
        id: Option<AddedAccount>,
        status: &ClaudeStatus,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (key, label, detail, value) = match &id {
            Some(a) => (
                a.id.clone(),
                a.label.clone(),
                None,
                format!("claude:{}", a.id),
            ),
            None => (
                "default".to_owned(),
                "Claude Code's own sign-in".to_owned(),
                Some("also the one your terminals use"),
                "subscription".to_owned(),
            ),
        };
        let (rename, remove) = (id.clone(), id.clone());
        let weak = cx.entity().downgrade();
        let (sign_in_id, sign_out_id, sign_out_label) = (
            id.as_ref().map(|a| a.id.clone()),
            id.as_ref().map(|a| a.id.clone()),
            label.clone(),
        );
        div()
            .border_t_1()
            .border_color(theme::widget_border())
            .pt(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child(label.clone()),
                    )
                    .when_some(detail, |d, t| d.child(muted(format!("· {t}"))))
                    .child(div().flex_1())
                    .when_some(rename, |d, a| {
                        d.child(
                            crate::workbench::parts::action_button(
                                SharedString::from(format!("rename-{}", a.id)),
                                icons::EDIT,
                            )
                            .on_click(move |_, window, cx| {
                                let id = a.id.clone();
                                let weak = weak.clone();
                                quick_input::prompt_with(
                                    "Rename the account",
                                    a.label.clone(),
                                    move |name, _, cx| {
                                        if !name.trim().is_empty() {
                                            rename_account(&id, &name);
                                        }
                                        let _ = weak.update(cx, |this, cx| this.refresh(cx));
                                    },
                                    window,
                                    cx,
                                )
                            }),
                        )
                    })
                    .when_some(remove, |d, a| {
                        d.child(
                            crate::workbench::parts::action_button(
                                SharedString::from(format!("remove-{}", a.id)),
                                icons::TRASH,
                            )
                            .on_click(cx.listener(
                                move |_, _: &ClickEvent, window, cx| {
                                    Self::remove(a.clone(), window, cx)
                                },
                            )),
                        )
                    }),
            )
            .child(if status.logged_in {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon(icons::CHECK, px(14.)).text_color(rgb(0x89d185)))
                    .child(format!(
                        "Signed in{}{}",
                        status
                            .account
                            .as_ref()
                            .map(|a| format!(" as {a}"))
                            .unwrap_or_default(),
                        status
                            .subscription
                            .as_ref()
                            .map(|s| format!(" ({s})"))
                            .unwrap_or_default()
                    ))
                    .when_some(status.auth_method.clone(), |d, m| {
                        d.child(muted(format!("· {m}")))
                    })
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(theme::description_foreground())
                    .child(icon(icons::CLOSE, px(14.)).text_color(theme::description_foreground()))
                    .child("Not signed in")
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(if status.logged_in {
                        button(format!("signout-{key}"), "Sign Out", false)
                            .on_click(cx.listener(move |_, _: &ClickEvent, window, cx| {
                                Self::sign_out(
                                    sign_out_id.clone(),
                                    sign_out_label.clone(),
                                    window,
                                    cx,
                                )
                            }))
                            .into_any_element()
                    } else {
                        button(format!("signin-{key}"), "Sign In", true)
                            .on_click(move |_, window, cx| {
                                Self::sign_in(sign_in_id.clone(), window, cx)
                            })
                            .into_any_element()
                    })
                    .child(use_for(
                        "claude",
                        value,
                        if id.is_some() {
                            format!("\"{label}\"")
                        } else {
                            label.clone()
                        },
                        cx,
                    )),
            )
            .into_any_element()
    }
}

impl Render for AccountsEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(s) = self.snapshot.clone() else {
            return page(
                "accounts",
                "Accounts",
                "The logins the chat can use. Credentials stay on this machine.",
            )
            .child(div().px(px(32.)).child(muted("Checking…")))
            .into_any_element();
        };
        let mut claude = card(icons::SPARKLE, "Claude subscriptions");
        claude = claude.child(
            div().absolute().top(px(14.)).right(px(14.)).child(
                crate::workbench::parts::action_button("accounts-refresh", icons::REFRESH)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.refresh(cx))),
            ),
        );
        let claude = if !s.claude.installed {
            claude
                .child(div().child("Claude Code is not installed. Install it, then sign in with your Claude account:"))
                .child(mono("npm install -g @anthropic-ai/claude-code"))
                .child(div().flex().child(button("install-claude", "Install in a Terminal", true).on_click(|_, window, cx| {
                    crate::platform::commands::execute_with(
                        "workbench.action.terminal.sendSequence",
                        Some("npm install -g @anthropic-ai/claude-code\r".into()),
                        window,
                        cx,
                    )
                })))
        } else {
            let mut c = claude.child(muted(format!(
                "The chat runs Claude Code {} on this machine ({}) with a subscription's own sign-in, so that plan's usage \
                 applies. Each account keeps its own sign-in; pick the one the chat uses.",
                s.claude.version.clone().unwrap_or_default(),
                s.claude.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default()
            )));
            c = c.child(self.claude_account(None, &s.claude, cx));
            for (a, status) in &s.added {
                c = c.child(self.claude_account(Some(a.clone()), status, cx));
            }
            c.child(div().flex().child(
                button("add-account", "Add Another Claude Account…", false).on_click({
                    let weak = cx.entity().downgrade();
                    move |_, window, cx| Self::add(weak.clone(), window, cx)
                }),
            ))
        };
        let key = card(icons::KEY, "Anthropic API key")
            .child(muted("Billed per token to your Anthropic Console account. Create a key at console.anthropic.com."))
            .child(match &s.key {
                Some(masked) => div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(mono(masked.clone()))
                    .child(button("remove-key", "Remove", false).on_click(cx.listener(|_, _: &ClickEvent, window, cx| {
                        Self::remove_secret(API_KEY, "API key", window, cx)
                    })))
                    .child(use_for("key", "apiKey".into(), "the API key".into(), cx))
                    .into_any_element(),
                None => div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(340.)).child(Input::new(&self.key_input)))
                    .child(button("save-key", "Save", true).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.save_key(window, cx))))
                    .into_any_element(),
            })
            .when_some(self.problem.clone(), |d, p| d.child(div().text_color(rgb(0xf48771)).child(p)));
        // Only for one saved before: nothing here needs it.
        let github = s.github.as_ref().map(|masked| {
            card(icons::GITHUB, "GitHub")
                .child(muted(
                    "A token saved by an earlier build. Code Designer Studio does not use it: remove it unless the web build still needs it.",
                ))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(mono(masked.clone()))
                        .child(button("remove-github", "Remove", false).on_click(cx.listener(
                            |_, _: &ClickEvent, window, cx| {
                                Self::remove_secret(GITHUB_TOKEN, "GitHub token", window, cx)
                            },
                        ))),
                )
        });
        let codex = card(icons::COMMENT_DISCUSSION, "ChatGPT").child(div().child(format!(
            "{} Using a ChatGPT sign-in in the chat is not available yet: it comes with a Codex engine for the panel.",
            if s.codex { "OpenAI's Codex CLI is installed." } else { "OpenAI's Codex CLI is not installed." }
        )));
        page(
            "accounts",
            "Accounts",
            "The logins the chat can use. Credentials stay on this machine.",
        )
        .child(
            div()
                .max_w(px(760.))
                .mx_auto()
                .px(px(32.))
                .pb(px(48.))
                .text_size(px(13.))
                .when_some(s.unreadable.clone(), |d, e| {
                    d.child(div().pb(px(12.)).text_color(rgb(0xf48771)).child(e))
                })
                .child(claude)
                .child(key)
                .children(github)
                .child(codex),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_and_checks_keys_as_the_web_build() {
        assert_eq!(
            mask("sk-ant-api03-abcdefghijklmnopqrstuvwxyz"),
            "sk-ant-api…wxyz"
        );
        assert_eq!(mask("short"), "••••");
        assert!(is_plausible_anthropic_key(
            "sk-ant-api03-abcdefghijklmnopqrst"
        ));
        assert!(!is_plausible_anthropic_key("sk-ant-short"));
        assert!(!is_plausible_anthropic_key(
            "ghp_abcdefghijklmnopqrstuvwxyz"
        ));
    }

    #[test]
    fn a_damaged_accounts_file_is_an_error_not_an_empty_one() {
        let dir = std::env::temp_dir().join(format!("cds-accounts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("accounts.json");
        assert_eq!(read_accounts(&file), Ok(json!({})));
        for damaged in ["", "{\"claudeAccounts\": [", "[]"] {
            std::fs::write(&file, damaged).unwrap();
            assert!(read_accounts(&file).is_err(), "{damaged}");
        }
        std::fs::write(&file, r#"{"claudeAccounts": []}"#).unwrap();
        assert!(read_accounts(&file).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    #[test]
    fn plain_secrets_are_encrypted_and_still_read() {
        let mut data = json!({
            "anthropicApiKey": "sk-ant-1", "claudeAccounts": [{"id": "a", "label": "Work"}],
        });
        assert!(protect_plain(&mut data));
        assert!(!data.to_string().contains("sk-ant-1"));
        assert_eq!(secret_in(&data, API_KEY), Secret::Is("sk-ant-1".into()));
        assert_eq!(secret_in(&data, GITHUB_TOKEN), Secret::Missing);
        assert_eq!(data["claudeAccounts"][0]["label"], "Work");
        // Nothing left to do.
        assert!(!protect_plain(&mut data));
        put_secret(&mut data, API_KEY, None);
        assert_eq!(secret_in(&data, API_KEY), Secret::Missing);
        data["githubTokenProtected"] = json!("00ff");
        assert_eq!(secret_in(&data, GITHUB_TOKEN), Secret::Unreadable);
    }
}
