//! Agents & Skills (`web/src/contrib/customizations/`, `server/src/chat/customizations.ts`, `hooks.ts`): Claude
//! Code's agents, skills, slash commands, instruction files (CLAUDE.md) and hooks, for you and for the open folder,
//! with the built-in and plugin ones Claude Code reports listed read-only. New ones start from a template and open
//! in the editor; what is here is what the chat uses.
//!   agents        ~/.claude/agents/<name>.md            <folder>/.claude/agents/<name>.md
//!   skills        ~/.claude/skills/<name>/SKILL.md      <folder>/.claude/skills/<name>/SKILL.md
//!   commands      ~/.claude/commands/<name>.md          <folder>/.claude/commands/<name>.md   (/name in the chat)
//!   instructions  ~/.claude/CLAUDE.md                   <folder>/CLAUDE.md, <folder>/.claude/CLAUDE.md
//!   hooks         ~/.claude/settings.json, <folder>/.claude/settings.json and settings.local.json, under `hooks`

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, PromptLevel, Render, SharedString, StatefulInteractiveElement,
    Styled, Window,
    component::input::{Input, InputState},
    component::menu::{DropdownMenu, PopupMenuItem},
    div,
    prelude::FluentBuilder,
    px, rgb,
};
use serde_json::{Map, Value, json};

use super::accounts::{button, card, muted, page};
use crate::{
    base::icons::{self, Glyph, icon},
    platform::dialogs,
    theme,
};

pub const CUSTOMIZATIONS: &str = "workbench.customizations";

// ── Files ───────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Agent,
    Skill,
    Command,
    Instructions,
}

impl Kind {
    fn noun(self) -> &'static str {
        match self {
            Kind::Agent => "Agent",
            Kind::Skill => "Skill",
            Kind::Command => "Command",
            Kind::Instructions => "Instructions",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    User,
    Project,
}

#[derive(Clone, Debug)]
pub struct Customization {
    pub kind: Kind,
    pub scope: Scope,
    pub name: String,
    pub description: String,
    pub path: PathBuf,
    /// Agents: the model it asks for, if any.
    pub model: Option<String>,
}

fn home() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// The simple front matter Claude Code's files use: `key: value` lines, quoted or folded (`>`/`|`) values.
pub fn front_matter(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(rest) = text.strip_prefix("---") else {
        return out;
    };
    let rest = rest
        .trim_start_matches('\r')
        .strip_prefix('\n')
        .unwrap_or(rest);
    let Some(end) = rest.find("\n---") else {
        return out;
    };
    let lines: Vec<&str> = rest[..end].lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.is_empty()
            || !key.starts_with(|c: char| c.is_ascii_alphabetic())
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            continue;
        }
        let mut value = value.trim().to_owned();
        if matches!(value.as_str(), ">" | "|" | ">-" | "|-") {
            let fold = value.starts_with('>');
            let mut block = Vec::new();
            while i < lines.len()
                && lines[i].starts_with(char::is_whitespace)
                && !lines[i].trim().is_empty()
            {
                block.push(lines[i].trim());
                i += 1;
            }
            value = block.join(if fold { " " } else { "\n" });
        } else if value.len() >= 2
            && ((value.starts_with('"') && value.ends_with('"'))
                || (value.starts_with('\'') && value.ends_with('\'')))
        {
            value = value[1..value.len() - 1].to_owned();
        }
        out.insert(key.to_owned(), value);
    }
    out
}

fn root(scope: Scope, cwd: Option<&Path>) -> Option<PathBuf> {
    match scope {
        Scope::User => Some(home().join(".claude")),
        Scope::Project => cwd.map(|c| c.join(".claude")),
    }
}

fn read(path: &Path) -> HashMap<String, String> {
    front_matter(&std::fs::read_to_string(path).unwrap_or_default())
}

fn sorted_entries(dir: &Path) -> Vec<std::fs::DirEntry> {
    let mut e: Vec<_> = std::fs::read_dir(dir)
        .map(|r| r.flatten().collect())
        .unwrap_or_default();
    e.sort_by_key(|e| e.file_name());
    e
}

pub fn list(cwd: Option<&Path>) -> Vec<Customization> {
    let mut out = Vec::new();
    for scope in [Scope::User, Scope::Project] {
        let Some(root) = root(scope, cwd) else {
            continue;
        };
        for e in sorted_entries(&root.join("agents")) {
            let path = e.path();
            if path.extension().is_some_and(|x| x == "md") && path.is_file() {
                let fm = read(&path);
                let stem = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                out.push(Customization {
                    kind: Kind::Agent,
                    scope,
                    name: fm
                        .get("name")
                        .filter(|n| !n.is_empty())
                        .cloned()
                        .unwrap_or(stem),
                    description: fm.get("description").cloned().unwrap_or_default(),
                    model: fm.get("model").filter(|m| !m.is_empty()).cloned(),
                    path,
                });
            }
        }
        for e in sorted_entries(&root.join("skills")) {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path().join("SKILL.md");
            if name.starts_with('.') || !e.path().is_dir() || !path.is_file() {
                continue;
            }
            let fm = read(&path);
            out.push(Customization {
                kind: Kind::Skill,
                scope,
                name: fm
                    .get("name")
                    .filter(|n| !n.is_empty())
                    .cloned()
                    .unwrap_or(name),
                description: fm.get("description").cloned().unwrap_or_default(),
                model: None,
                path,
            });
        }
        // Custom slash commands: <name>.md in commands/, and one folder deep (commands/<group>/<name>.md).
        let mut scan = vec![(root.join("commands"), 0)];
        while let Some((dir, depth)) = scan.pop() {
            for e in sorted_entries(&dir) {
                let path = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                if path.is_dir() && depth == 0 && !name.starts_with('.') {
                    scan.push((path, 1));
                } else if path.is_file() && name.ends_with(".md") {
                    out.push(Customization {
                        kind: Kind::Command,
                        scope,
                        name: name.trim_end_matches(".md").to_owned(),
                        description: read(&path).get("description").cloned().unwrap_or_default(),
                        model: None,
                        path,
                    });
                }
            }
        }
    }
    let mut instructions = vec![(
        Scope::User,
        home().join(".claude").join("CLAUDE.md"),
        "Your instructions (every folder)",
    )];
    if let Some(cwd) = cwd {
        instructions.push((
            Scope::Project,
            cwd.join("CLAUDE.md"),
            "Project instructions (shared with the repository)",
        ));
        instructions.push((
            Scope::Project,
            cwd.join(".claude").join("CLAUDE.md"),
            "Project instructions (.claude folder)",
        ));
    }
    for (scope, path, description) in instructions {
        if path.is_file() {
            out.push(Customization {
                kind: Kind::Instructions,
                scope,
                name: "CLAUDE.md".into(),
                description: description.into(),
                model: None,
                path,
            });
        }
    }
    out
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    name.len() <= 64
        && chars
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn yaml_string(text: &str) -> String {
    let plain = text
        .chars()
        .all(|c| c.is_alphanumeric() || " _.,()'/-".contains(c))
        && text.trim() == text;
    if plain {
        text.to_owned()
    } else {
        Value::String(text.to_owned()).to_string()
    }
}

pub fn template(kind: Kind, name: &str, description: &str) -> String {
    let d = yaml_string(description);
    match kind {
        Kind::Agent => format!(
            "---\nname: {name}\ndescription: {d}\ntools: Read, Grep, Glob\nmodel: inherit\n---\n\nYou are a specialist for this task. Describe here what the agent does, how it works and what it returns.\n"
        ),
        Kind::Command => format!(
            "---\ndescription: {d}\nargument-hint: [what to work on]\n---\n\nWrite the prompt this command sends. $ARGUMENTS is replaced by what follows the command.\n"
        ),
        Kind::Skill => {
            let title: Vec<String> = name
                .split('-')
                .map(|w| {
                    let mut c = w.chars();
                    c.next()
                        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                        .unwrap_or_default()
                })
                .collect();
            format!(
                "---\nname: {name}\ndescription: {d}\n---\n\n# {}\n\nWrite the steps, conventions and checks Claude should follow when this skill applies.\n",
                title.join(" ")
            )
        }
        Kind::Instructions => {
            "# Instructions\n\nWhat Claude should know and do in every conversation here.\n".into()
        }
    }
}

/// Creates an agent, skill, command or instructions file from a template; refuses to overwrite one.
pub fn create(
    kind: Kind,
    scope: Scope,
    cwd: Option<&Path>,
    name: &str,
    description: &str,
) -> Result<PathBuf, String> {
    let root = root(scope, cwd)
        .ok_or("Open a folder for a project agent, skill, command or instructions file.")?;
    let path = if kind == Kind::Instructions {
        match scope {
            Scope::User => root.join("CLAUDE.md"),
            Scope::Project => cwd.map(|c| c.join("CLAUDE.md")).unwrap_or_default(),
        }
    } else {
        if !valid_name(name) {
            return Err("A name is lower-case letters, digits and dashes.".into());
        }
        if description.trim().is_empty() {
            return Err("A description is needed: it is how Claude decides when to use it.".into());
        }
        match kind {
            Kind::Agent => root.join("agents").join(format!("{name}.md")),
            Kind::Command => root.join("commands").join(format!("{name}.md")),
            _ => root.join("skills").join(name).join("SKILL.md"),
        }
    };
    if path.exists() {
        return Err(format!("{} already exists.", path.display()));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(&path, template(kind, name, description.trim())).map_err(|e| e.to_string())?;
    Ok(path)
}

// ── Hooks ───────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HookScope {
    User,
    Project,
    Local,
}

const HOOK_SCOPES: [(HookScope, &str); 3] = [
    (
        HookScope::User,
        "You, in every folder (~/.claude/settings.json)",
    ),
    (
        HookScope::Project,
        "This folder, shared (.claude/settings.json)",
    ),
    (
        HookScope::Local,
        "This folder, this machine only (.claude/settings.local.json)",
    ),
];

/// Each event, what it is for, and whether its matcher picks tools.
pub const HOOK_EVENTS: [(&str, &str, bool); 9] = [
    (
        "PreToolUse",
        "Before a tool runs. Exit code 2 blocks it and tells Claude why (stderr).",
        true,
    ),
    (
        "PostToolUse",
        "After a tool ran, e.g. to format an edited file.",
        true,
    ),
    (
        "UserPromptSubmit",
        "When you send a message, before Claude sees it.",
        false,
    ),
    ("Stop", "When Claude finishes answering.", false),
    ("SubagentStop", "When a subagent finishes.", false),
    (
        "SessionStart",
        "When a chat starts or resumes; its output is added as context.",
        false,
    ),
    ("SessionEnd", "When a chat ends.", false),
    (
        "Notification",
        "When Claude Code sends a notification (waiting for approval, idle).",
        false,
    ),
    (
        "PreCompact",
        "Before a long conversation is summarized.",
        false,
    ),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Hook {
    pub scope: HookScope,
    pub event: String,
    pub matcher: String,
    pub command: String,
    pub timeout: Option<f64>,
    /// Where it is in the file, to remove it.
    pub group: usize,
    pub index: usize,
    pub path: PathBuf,
}

pub fn settings_file(scope: HookScope, cwd: Option<&Path>) -> Option<PathBuf> {
    match scope {
        HookScope::User => Some(home().join(".claude").join("settings.json")),
        HookScope::Project => cwd.map(|c| c.join(".claude").join("settings.json")),
        HookScope::Local => cwd.map(|c| c.join(".claude").join("settings.local.json")),
    }
}

fn read_settings(path: &Path) -> Result<Map<String, Value>, String> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(Map::new());
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(&text).map_err(|e| e.to_string())? {
        Value::Object(o) => Ok(o),
        _ => Err(format!(
            "{} does not hold a settings object.",
            path.display()
        )),
    }
}

/// The hooks in one settings object, flattened.
pub fn hooks_in(settings: &Map<String, Value>, scope: HookScope, path: &Path) -> Vec<Hook> {
    let mut out = Vec::new();
    let Some(events) = settings.get("hooks").and_then(Value::as_object) else {
        return out;
    };
    for (event, groups) in events {
        let Some(groups) = groups.as_array() else {
            continue;
        };
        for (group, g) in groups.iter().enumerate() {
            let matcher = g.get("matcher").and_then(Value::as_str).unwrap_or_default();
            let hooks = g
                .get("hooks")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for (index, h) in hooks.iter().enumerate() {
                let Some(command) = h
                    .get("command")
                    .and_then(Value::as_str)
                    .filter(|_| h.get("type").and_then(Value::as_str) == Some("command"))
                else {
                    continue;
                };
                out.push(Hook {
                    scope,
                    event: event.clone(),
                    matcher: matcher.to_owned(),
                    command: command.to_owned(),
                    timeout: h.get("timeout").and_then(Value::as_f64),
                    group,
                    index,
                    path: path.to_owned(),
                });
            }
        }
    }
    out
}

pub fn list_hooks(cwd: Option<&Path>) -> (Vec<Hook>, Vec<String>) {
    let mut hooks = Vec::new();
    let mut errors = Vec::new();
    for (scope, _) in HOOK_SCOPES {
        let Some(path) = settings_file(scope, cwd) else {
            continue;
        };
        match read_settings(&path) {
            Ok(s) => hooks.extend(hooks_in(&s, scope, &path)),
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    (hooks, errors)
}

/// Adds a hook to a settings object (into the group with the same matcher, if there is one).
pub fn with_hook(
    mut settings: Map<String, Value>,
    event: &str,
    matcher: &str,
    command: &str,
    timeout: Option<u64>,
) -> Map<String, Value> {
    let mut hook = json!({ "type": "command", "command": command });
    if let Some(t) = timeout {
        hook["timeout"] = t.into();
    }
    let hooks = settings
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut();
    let Some(hooks) = hooks else {
        return settings;
    };
    let groups = hooks.entry(event).or_insert_with(|| json!([]));
    let Some(groups) = groups.as_array_mut() else {
        return settings;
    };
    if let Some(g) = groups
        .iter_mut()
        .find(|g| g.get("matcher").and_then(Value::as_str).unwrap_or_default() == matcher)
    {
        match g.get_mut("hooks").and_then(Value::as_array_mut) {
            Some(list) => list.push(hook),
            None => g["hooks"] = json!([hook]),
        }
    } else if matcher.is_empty() {
        groups.push(json!({ "hooks": [hook] }));
    } else {
        groups.push(json!({ "matcher": matcher, "hooks": [hook] }));
    }
    settings
}

/// Removes one hook, and the group, event and `hooks` key when they are left empty.
pub fn without_hook(
    mut settings: Map<String, Value>,
    event: &str,
    group: usize,
    index: usize,
) -> Result<Map<String, Value>, String> {
    let gone = || "That hook is no longer there.".to_owned();
    let hooks = settings
        .get_mut("hooks")
        .and_then(Value::as_object_mut)
        .ok_or_else(gone)?;
    let groups = hooks
        .get_mut(event)
        .and_then(Value::as_array_mut)
        .ok_or_else(gone)?;
    let list = groups
        .get_mut(group)
        .and_then(|g| g.get_mut("hooks"))
        .and_then(Value::as_array_mut)
        .ok_or_else(gone)?;
    if index >= list.len() {
        return Err(gone());
    }
    list.remove(index);
    if list.is_empty() {
        groups.remove(group);
    }
    if groups.is_empty() {
        hooks.remove(event);
    }
    if hooks.is_empty() {
        settings.remove("hooks");
    }
    Ok(settings)
}

fn update_settings(
    scope: HookScope,
    cwd: Option<&Path>,
    change: impl FnOnce(Map<String, Value>) -> Result<Map<String, Value>, String>,
) -> Result<(), String> {
    let path = settings_file(scope, cwd).ok_or("Open a folder for project hooks.")?;
    let next = change(read_settings(&path)?)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(&Value::Object(next)).map_err(|e| e.to_string())?;
    crate::base::safe_file::write(&path, format!("{text}\n").as_bytes()).map_err(|e| e.to_string())
}

// ── The screen ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Files(Kind),
    Hooks,
}

const TABS: [(Tab, &str, Glyph, &str); 5] = [
    (
        Tab::Files(Kind::Agent),
        "Agents",
        icons::HUBOT,
        "Specialists Claude can hand work to, or that a chat can run as. Each has its own instructions, tools and model.",
    ),
    (
        Tab::Files(Kind::Skill),
        "Skills",
        icons::LIGHTBULB,
        "Know-how Claude loads when a task matches its description; also run as /name in the chat.",
    ),
    (
        Tab::Files(Kind::Command),
        "Commands",
        icons::TERMINAL,
        "Saved prompts you run as /name in the chat; $ARGUMENTS is what you type after the name.",
    ),
    (
        Tab::Files(Kind::Instructions),
        "Instructions",
        icons::BOOK,
        "CLAUDE.md files: what Claude should know in every conversation, for you or for this folder.",
    ),
    (
        Tab::Hooks,
        "Hooks",
        icons::SYMBOL_EVENT,
        "Shell commands Claude Code runs at points of a conversation: to check a command before it runs, format a file Claude edited, or notify you when it stops.",
    ),
];

/// The new-file or new-hook form's choices (its text fields are inputs).
struct Form {
    scope: Scope,
    hook_scope: HookScope,
    event: &'static str,
    problem: Option<String>,
}

pub struct CustomizationsEditor {
    focus: FocusHandle,
    tab: Tab,
    items: Vec<Customization>,
    hooks: Vec<Hook>,
    hook_errors: Vec<String>,
    form: Option<Form>,
    name: Entity<InputState>,
    description: Entity<InputState>,
    matcher: Entity<InputState>,
    command: Entity<InputState>,
    timeout: Entity<InputState>,
}

impl CustomizationsEditor {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let mut this = Self {
            focus: cx.focus_handle(),
            tab: Tab::Files(Kind::Agent),
            items: Vec::new(),
            hooks: Vec::new(),
            hook_errors: Vec::new(),
            form: None,
            name: input("mips-reviewer", window, cx),
            description: input(
                "Reviews MIPS assembly for timing and hazard bugs",
                window,
                cx,
            ),
            matcher: input("Edit|Write  (empty: every tool)", window, cx),
            command: input("powershell -File .claude/hooks/check.ps1", window, cx),
            timeout: input("60", window, cx),
        };
        this.load(cx);
        this
    }

    fn folder(cx: &App) -> Option<PathBuf> {
        crate::contrib::files::folder(cx)
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let folder = Self::folder(cx);
        self.items = list(folder.as_deref());
        let (hooks, errors) = list_hooks(folder.as_deref());
        self.hooks = hooks;
        self.hook_errors = errors;
        cx.notify();
    }

    fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let folder = Self::folder(cx).is_some();
        for input in [
            &self.name,
            &self.description,
            &self.matcher,
            &self.command,
            &self.timeout,
        ] {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.form = Some(Form {
            scope: if folder { Scope::Project } else { Scope::User },
            hook_scope: if folder {
                HookScope::Local
            } else {
                HookScope::User
            },
            event: HOOK_EVENTS[0].0,
            problem: None,
        });
        cx.notify();
    }

    fn create(&mut self, kind: Kind, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let folder = Self::folder(cx);
        let name = self.name.read(cx).value().trim().to_owned();
        let description = self.description.read(cx).value().to_string();
        match create(kind, form.scope, folder.as_deref(), &name, &description) {
            Ok(path) => {
                self.form = None;
                self.load(cx);
                crate::contrib::files::open_file(&path, true, window, cx);
            }
            Err(e) => {
                if let Some(f) = &mut self.form {
                    f.problem = Some(e);
                }
                cx.notify();
            }
        }
    }

    fn add_hook(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let folder = Self::folder(cx);
        let tools = HOOK_EVENTS.iter().any(|e| e.0 == form.event && e.2);
        let matcher = if tools {
            self.matcher.read(cx).value().trim().to_owned()
        } else {
            String::new()
        };
        let command = self.command.read(cx).value().trim().to_owned();
        let timeout_text = self.timeout.read(cx).value().trim().to_owned();
        let timeout = if timeout_text.is_empty() {
            Ok(None)
        } else {
            timeout_text
                .parse::<u64>()
                .ok()
                .filter(|t| (1..=3600).contains(t))
                .map(Some)
                .ok_or("The timeout is seconds, 1 to 3600.".to_owned())
        };
        let event = form.event;
        let result = if command.is_empty() {
            Err("A command is needed.".to_owned())
        } else {
            timeout.and_then(|timeout| {
                update_settings(form.hook_scope, folder.as_deref(), |s| {
                    Ok(with_hook(s, event, &matcher, &command, timeout))
                })
            })
        };
        match result {
            Ok(()) => {
                self.form = None;
                self.load(cx);
            }
            Err(e) => {
                if let Some(f) = &mut self.form {
                    f.problem = Some(e);
                }
                cx.notify();
            }
        }
    }

    fn remove(&mut self, item: Customization, window: &mut Window, cx: &mut Context<Self>) {
        // A skill is its folder.
        let target = if item.kind == Kind::Skill {
            item.path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(item.path.clone())
        } else {
            item.path.clone()
        };
        let what = if item.kind == Kind::Instructions {
            item.path.display().to_string()
        } else {
            format!("the {} '{}'", item.kind.noun().to_lowercase(), item.name)
        };
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Delete {what}?"),
            Some(&format!("{} is permanently deleted.", target.display())),
            &["Delete", "Cancel"],
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let result = if target.is_dir() {
                std::fs::remove_dir_all(&target)
            } else {
                std::fs::remove_file(&target)
            };
            let _ = this.update(cx, |this, cx| {
                if let Err(e) = result {
                    this.hook_errors = vec![format!("{}: {e}", target.display())];
                }
                this.load(cx);
            });
        })
        .detach();
    }

    fn remove_hook(&mut self, hook: Hook, window: &mut Window, cx: &mut Context<Self>) {
        let answer = dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Remove the {} hook?", hook.event),
            Some(&format!(
                "{}\n\nIt is removed from {}.",
                hook.command,
                hook.path.display()
            )),
            &["Remove", "Cancel"],
        );
        cx.spawn(async move |this, cx| {
            if answer.await != Ok(0) {
                return;
            }
            let _ = this.update(cx, |this, cx| {
                let folder = Self::folder(cx);
                if let Err(e) = update_settings(hook.scope, folder.as_deref(), |s| {
                    without_hook(s, &hook.event, hook.group, hook.index)
                }) {
                    this.hook_errors = vec![e];
                }
                this.load(cx);
            });
        })
        .detach();
    }

    /// Claude Code's own and plugins' agents and skills, which are not files here (from its initialize answer).
    fn others(&self, kind: Kind, cx: &App) -> Vec<(String, String, Option<String>)> {
        let Some(caps) = super::capabilities(cx) else {
            return Vec::new();
        };
        let own: Vec<&str> = self
            .items
            .iter()
            .filter(|i| i.kind == kind)
            .map(|i| i.name.as_str())
            .collect();
        let s = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let list = |k: &str| {
            caps.get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        match kind {
            Kind::Agent => list("agents")
                .iter()
                .filter(|a| !own.contains(&s(a, "name").as_str()) && !s(a, "name").is_empty())
                .map(|a| {
                    (
                        s(a, "name"),
                        s(a, "description"),
                        Some(s(a, "model")).filter(|m| !m.is_empty()),
                    )
                })
                .collect(),
            Kind::Skill => list("commands")
                .iter()
                .filter(|c| {
                    c.get("builtin").and_then(Value::as_bool) != Some(true)
                        && !own.contains(&s(c, "name").as_str())
                        && !s(c, "name").is_empty()
                })
                .map(|c| (s(c, "name"), s(c, "description"), None))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn row(
        id: SharedString,
        glyph: Glyph,
        title: AnyElement,
        detail: AnyElement,
        actions: Vec<AnyElement>,
    ) -> AnyElement {
        div()
            .id(id)
            .flex()
            .items_start()
            .gap(px(10.))
            .py(px(6.))
            .child(
                div()
                    .pt(px(2.))
                    .child(icon(glyph, px(16.)).text_color(theme::description_foreground())),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(title)
                    .child(detail),
            )
            .children(actions)
            .into_any_element()
    }

    fn action(id: String, glyph: Glyph, tip: &'static str) -> gpui_kit::Stateful<gpui_kit::Div> {
        crate::workbench::parts::action_button(SharedString::from(id), glyph)
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(w, cx))
    }

    fn render_new_form(&self, kind: Kind, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let folder = Self::folder(cx).is_some();
        let label = |t: &'static str| {
            div()
                .w(px(100.))
                .flex_none()
                .text_color(theme::description_foreground())
                .child(t)
        };
        let weak = cx.entity().downgrade();
        let scope = form.scope;
        let scope_label = match scope {
            Scope::User => "You, in every folder",
            Scope::Project => "This folder (shared with the repository)",
        };
        let title = match kind {
            Kind::Instructions => "New instructions file".to_owned(),
            k => format!("New {}", k.noun().to_lowercase()),
        };
        let mut c = card(icons::ADD, "New")
            .child(div().text_size(px(14.)).child(title))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(label("For"))
                    .child(drop_button("custom-scope", scope_label).dropdown_menu(
                        move |mut menu, _, _| {
                            for (s, t, enabled) in [
                                (Scope::User, "You, in every folder", true),
                                (
                                    Scope::Project,
                                    "This folder (shared with the repository)",
                                    folder,
                                ),
                            ] {
                                let weak = weak.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(t)
                                        .checked(s == scope)
                                        .disabled(!enabled)
                                        .on_click(move |_, _, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                if let Some(f) = &mut this.form {
                                                    f.scope = s;
                                                }
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        },
                    )),
            );
        if kind != Kind::Instructions {
            for (t, input) in [("Name", &self.name), ("Description", &self.description)] {
                c = c.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(label(t))
                        .child(div().flex_1().child(Input::new(input))),
                );
            }
        }
        c.when_some(form.problem.clone(), |d, p| {
            d.child(div().text_color(rgb(0xf48771)).child(p))
        })
        .child(
            div()
                .flex()
                .gap(px(8.))
                .child(button("custom-create", "Create and Edit", true).on_click(
                    cx.listener(move |this, _, window, cx| this.create(kind, window, cx)),
                ))
                .child(
                    button("custom-cancel", "Cancel", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.form = None;
                            cx.notify();
                        },
                    )),
                ),
        )
        .into_any_element()
    }

    fn render_hook_form(&self, form: &Form, cx: &mut Context<Self>) -> AnyElement {
        let folder = Self::folder(cx).is_some();
        let label = |t: &'static str| {
            div()
                .w(px(100.))
                .flex_none()
                .text_color(theme::description_foreground())
                .child(t)
        };
        let field = |t: &'static str, input: &Entity<InputState>| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(label(t))
                .child(div().flex_1().child(Input::new(input)))
        };
        let (weak_scope, weak_event) = (cx.entity().downgrade(), cx.entity().downgrade());
        let scope = form.hook_scope;
        let event = form.event;
        let (_, help, tools) = HOOK_EVENTS
            .iter()
            .copied()
            .find(|e| e.0 == event)
            .unwrap_or(HOOK_EVENTS[0]);
        let scope_label = HOOK_SCOPES
            .iter()
            .find(|s| s.0 == scope)
            .map(|s| s.1)
            .unwrap_or_default();
        card(icons::ADD, "New hook")
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(label("For"))
                    .child(drop_button("hook-scope", scope_label).dropdown_menu(
                        move |mut menu, _, _| {
                            for (s, t) in HOOK_SCOPES {
                                let weak = weak_scope.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(t)
                                        .checked(s == scope)
                                        .disabled(s != HookScope::User && !folder)
                                        .on_click(move |_, _, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                if let Some(f) = &mut this.form {
                                                    f.hook_scope = s;
                                                }
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        },
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .child(label("When"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(drop_button("hook-event", event).dropdown_menu(
                                move |mut menu, _, _| {
                                    for (e, _, _) in HOOK_EVENTS {
                                        let weak = weak_event.clone();
                                        menu = menu.item(
                                            PopupMenuItem::new(e).checked(e == event).on_click(
                                                move |_, _, cx| {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        if let Some(f) = &mut this.form {
                                                            f.event = e;
                                                        }
                                                        cx.notify();
                                                    });
                                                },
                                            ),
                                        );
                                    }
                                    menu
                                },
                            ))
                            .child(muted(help)),
                    ),
            )
            .when(tools, |d| {
                d.child(field("Tools", &self.matcher))
                    .child(div().pl(px(110.)).child(muted(
                        "A tool name or a regular expression, e.g. Bash, Edit|Write, mcp__ps2__.*",
                    )))
            })
            .child(field("Command", &self.command))
            .child(
                div()
                    .pl(px(110.))
                    .child(muted("Runs in a shell with the event as JSON on stdin.")),
            )
            .child(field("Timeout (s)", &self.timeout))
            .when_some(form.problem.clone(), |d, p| {
                d.child(div().text_color(rgb(0xf48771)).child(p))
            })
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        button("hook-add", "Add Hook", true)
                            .on_click(cx.listener(|this, _, _, cx| this.add_hook(cx))),
                    )
                    .child(button("hook-cancel", "Cancel", false).on_click(cx.listener(
                        |this, _, _, cx| {
                            this.form = None;
                            cx.notify();
                        },
                    ))),
            )
            .into_any_element()
    }

    fn render_files(&self, kind: Kind, glyph: Glyph, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let folder = Self::folder(cx).is_some();
        let mut out = Vec::new();
        for scope in [Scope::Project, Scope::User] {
            if scope == Scope::Project && !folder {
                continue;
            }
            let mut c = card(
                glyph,
                if scope == Scope::User {
                    "Yours (every folder)"
                } else {
                    "This folder"
                },
            );
            let list: Vec<&Customization> = self
                .items
                .iter()
                .filter(|i| i.kind == kind && i.scope == scope)
                .collect();
            if list.is_empty() {
                c = c.child(muted("None yet."));
            }
            for item in list {
                let key = item.path.display().to_string();
                let (edit, del) = (item.path.clone(), item.clone());
                c = c.child(Self::row(
                    SharedString::from(format!("custom-{key}")),
                    glyph,
                    div()
                        .flex()
                        .child(item.name.clone())
                        .when_some(item.model.clone(), |d, m| d.child(muted(format!(" · {m}"))))
                        .into_any_element(),
                    muted(item.description.clone())
                        .text_size(px(12.))
                        .into_any_element(),
                    vec![
                        Self::action(format!("edit-{key}"), icons::EDIT, "Edit")
                            .on_click(move |_, window, cx| {
                                crate::contrib::files::open_file(&edit, true, window, cx)
                            })
                            .into_any_element(),
                        Self::action(format!("del-{key}"), icons::TRASH, "Delete")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.remove(del.clone(), window, cx)
                            }))
                            .into_any_element(),
                    ],
                ));
            }
            out.push(c.into_any_element());
        }
        let others = self.others(kind, cx);
        if !others.is_empty() {
            let mut c = card(glyph, "Built in and from plugins").child(muted("Read only"));
            for (name, description, model) in others {
                c = c.child(Self::row(
                    SharedString::from(format!("other-{name}")),
                    glyph,
                    div()
                        .flex()
                        .child(name)
                        .when_some(model, |d, m| d.child(muted(format!(" · {m}"))))
                        .into_any_element(),
                    muted(description).text_size(px(12.)).into_any_element(),
                    Vec::new(),
                ));
            }
            out.push(c.into_any_element());
        } else if matches!(kind, Kind::Agent | Kind::Skill) && super::capabilities(cx).is_none() {
            out.push(
                muted(if super::claude_info::loading(super::Engine::Claude, cx) {
                    "Asking Claude Code for its built-in and plugin ones…".to_owned()
                } else {
                    super::claude_info::problem(super::Engine::Claude, cx)
                        .map(|p| format!("Claude Code did not list its built-in ones: {p}"))
                        .unwrap_or_default()
                })
                .into_any_element(),
            );
        }
        out
    }

    fn render_hooks(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let folder = Self::folder(cx).is_some();
        let mut out: Vec<AnyElement> = self
            .hook_errors
            .iter()
            .map(|e| {
                div()
                    .text_color(rgb(0xf48771))
                    .child(e.clone())
                    .into_any_element()
            })
            .collect();
        for (scope, label) in HOOK_SCOPES {
            if scope != HookScope::User && !folder {
                continue;
            }
            let list: Vec<&Hook> = self.hooks.iter().filter(|h| h.scope == scope).collect();
            let mut c = card(icons::SYMBOL_EVENT, label);
            if list.is_empty() {
                c = c.child(muted("None."));
            }
            for h in list {
                let key = format!("{:?}-{}-{}-{}", h.scope, h.event, h.group, h.index);
                let (file, del) = (h.path.clone(), h.clone());
                let mut title = h.event.clone();
                if !h.matcher.is_empty() {
                    title += &format!(" · {}", h.matcher);
                }
                if let Some(t) = h.timeout {
                    title += &format!(" · {t}s");
                }
                c = c.child(Self::row(
                    SharedString::from(format!("hook-{key}")),
                    icons::SYMBOL_EVENT,
                    div().child(title).into_any_element(),
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(12.))
                        .child(h.command.clone())
                        .into_any_element(),
                    vec![
                        Self::action(
                            format!("hookfile-{key}"),
                            icons::GO_TO_FILE,
                            "Open the settings file",
                        )
                        .on_click(move |_, window, cx| {
                            crate::contrib::files::open_file(&file, true, window, cx)
                        })
                        .into_any_element(),
                        Self::action(format!("hookdel-{key}"), icons::TRASH, "Remove")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.remove_hook(del.clone(), window, cx)
                            }))
                            .into_any_element(),
                    ],
                ));
            }
            out.push(c.into_any_element());
        }
        out
    }
}

fn drop_button(id: &'static str, text: &'static str) -> gpui_kit::component::button::Button {
    use gpui_kit::component::Sizable;
    gpui_kit::component::button::Button::new(id)
        .label(text)
        .dropdown_caret(true)
        .xsmall()
}

impl Focusable for CustomizationsEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CustomizationsEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::claude_info::ensure(super::Engine::Claude, cx);
        let (tab, _, glyph, blurb) = TABS
            .iter()
            .copied()
            .find(|t| t.0 == self.tab)
            .unwrap_or(TABS[0]);
        let mut tabs = div()
            .flex()
            .flex_wrap()
            .gap(px(4.))
            .mb(px(10.))
            .border_b_1()
            .border_color(theme::widget_border());
        for (t, title, g, _) in TABS {
            let count = match t {
                Tab::Files(k) => self.items.iter().filter(|i| i.kind == k).count(),
                Tab::Hooks => self.hooks.len(),
            };
            let active = t == self.tab;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("custom-tab-{title}")))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(6.))
                    .cursor_pointer()
                    .border_b_2()
                    .border_color(if active {
                        theme::focus_border()
                    } else {
                        gpui_kit::transparent_black().into()
                    })
                    .when(!active, |d| d.text_color(theme::description_foreground()))
                    .child(icon(g, px(14.)).text_color(if active {
                        theme::foreground()
                    } else {
                        theme::description_foreground()
                    }))
                    .child(title)
                    .child(muted(count.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.tab = t;
                        this.form = None;
                        cx.notify();
                    })),
            );
        }
        let new_label: SharedString = match tab {
            Tab::Hooks => "Add Hook".into(),
            Tab::Files(k) => format!("New {}", k.noun()).into(),
        };
        let mut body =
            div()
                .px(px(32.))
                .pb(px(32.))
                .max_w(px(820.))
                .mx_auto()
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .mb(px(12.))
                        .child(div().flex_1())
                        .child(
                            button("custom-refresh", "Refresh", false).on_click(cx.listener(
                                |this, _, _, cx| {
                                    super::claude_info::reload(super::Engine::Claude, cx);
                                    this.load(cx)
                                },
                            )),
                        )
                        .child(button("custom-new", new_label, true).on_click(
                            cx.listener(|this, _, window, cx| this.open_form(window, cx)),
                        )),
                )
                .child(tabs)
                .child(muted(blurb).mb(px(14.)));
        if let Some(form) = &self.form {
            body = body.child(match tab {
                Tab::Files(k) => self.render_new_form(k, form, cx),
                Tab::Hooks => self.render_hook_form(form, cx),
            });
        }
        body = body.children(match tab {
            Tab::Files(k) => self.render_files(k, glyph, cx),
            Tab::Hooks => self.render_hooks(cx),
        });
        page(
            "customizations",
            "Agents & Skills",
            "Claude Code's agents, skills, commands, instructions and hooks, for you and for the open folder. What is here is what the chat uses.",
        )
        .track_focus(&self.focus)
        .child(body)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_front_matter_as_claude_code_writes_it() {
        let fm = front_matter(
            "---\nname: mips-reviewer\ndescription: >\n  Reviews MIPS\n  assembly\nmodel: \"opus\"\n---\nBody",
        );
        assert_eq!(fm["name"], "mips-reviewer");
        assert_eq!(fm["description"], "Reviews MIPS assembly");
        assert_eq!(fm["model"], "opus");
        assert!(front_matter("no front matter").is_empty());
    }

    #[test]
    fn makes_and_lists_project_files() {
        let dir = std::env::temp_dir().join(format!("cds-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = create(
            Kind::Skill,
            Scope::Project,
            Some(&dir),
            "port-codes",
            "Ports codes",
        )
        .unwrap();
        assert!(
            p.ends_with("skills/port-codes/SKILL.md")
                || p.ends_with("skills\\port-codes\\SKILL.md")
        );
        assert!(create(Kind::Skill, Scope::Project, Some(&dir), "port-codes", "x").is_err());
        assert!(create(Kind::Agent, Scope::Project, Some(&dir), "Bad Name", "x").is_err());
        create(
            Kind::Agent,
            Scope::Project,
            Some(&dir),
            "reviewer",
            "Reviews: code",
        )
        .unwrap();
        let found: Vec<_> = list(Some(&dir))
            .into_iter()
            .filter(|c| c.scope == Scope::Project)
            .collect();
        assert_eq!(found.len(), 2);
        let agent = found.iter().find(|c| c.kind == Kind::Agent).unwrap();
        assert_eq!(agent.description, "Reviews: code");
        assert_eq!(agent.model.as_deref(), Some("inherit"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adds_and_removes_hooks_keeping_other_settings() {
        let mut s = Map::new();
        s.insert("model".into(), json!("opus"));
        let s = with_hook(s, "PreToolUse", "Bash", "check.ps1", Some(30));
        let s = with_hook(s, "PreToolUse", "Bash", "second.ps1", None);
        let s = with_hook(s, "Stop", "", "notify.ps1", None);
        let hooks = hooks_in(&s, HookScope::Local, Path::new("x"));
        assert_eq!(hooks.len(), 3);
        assert_eq!(
            s["hooks"]["PreToolUse"][0]["hooks"][1]["command"],
            "second.ps1"
        );
        assert_eq!(s["hooks"]["Stop"][0].get("matcher"), None);
        let s = without_hook(s, "Stop", 0, 0).unwrap();
        let s = without_hook(s, "PreToolUse", 0, 0).unwrap();
        let s = without_hook(s, "PreToolUse", 0, 0).unwrap();
        assert_eq!(s.get("hooks"), None);
        assert_eq!(s["model"], "opus");
        assert!(without_hook(s, "Stop", 0, 0).is_err());
    }
}
