//! Code Designer's Debug page list (`web/src/contrib/debugCommands/debugCommandsModel.ts`): `Mods/debug-commands.json`,
//! a user-edited list of script commands (bots, lobby tools, memory pokes...) shown as cards and run in a terminal.
//! Read and written in Code Designer's format, so the same file serves every tool.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

/// The file inside the Mods folder.
pub const COMMANDS_FILE: &str = "debug-commands.json";

/// What separates a group's levels: "SOCOM II · Bots" is Bots under SOCOM II.
pub const GROUP_SEPARATOR: &str = " · ";

/// The optional fields, in the order the file writes them.
pub const FIELDS: [&str; 6] = [
    "description",
    "interpreter",
    "script",
    "args",
    "cwd",
    "readme",
];

/// One entry of `debug-commands.json`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DebugCommand {
    pub id: String,
    /// Section heading, e.g. "SOCOM II · Bots".
    pub group: String,
    pub name: String,
    pub description: String,
    /// Program that runs the script, e.g. "python". Empty for plain shell commands.
    pub interpreter: String,
    /// Script path, relative to the working folder (normally the Mods folder). Empty for plain commands.
    pub script: String,
    /// Script arguments, or the whole command line when there is no script.
    pub args: String,
    /// Working folder relative to the Mods folder ("" = Mods, ".." = its parent).
    pub cwd: String,
    /// Help: a Markdown file relative to the Mods folder, optionally `#heading`.
    pub readme: String,
    /// Fields Studio does not know, kept as they are.
    pub extra: Map<String, Value>,
}

impl DebugCommand {
    pub fn field(&self, key: &str) -> &str {
        match key {
            "id" => &self.id,
            "group" => &self.group,
            "name" => &self.name,
            "description" => &self.description,
            "interpreter" => &self.interpreter,
            "script" => &self.script,
            "args" => &self.args,
            "cwd" => &self.cwd,
            "readme" => &self.readme,
            _ => "",
        }
    }

    pub fn set_field(&mut self, key: &str, value: String) {
        match key {
            "id" => self.id = value,
            "group" => self.group = value,
            "name" => self.name = value,
            "description" => self.description = value,
            "interpreter" => self.interpreter = value,
            "script" => self.script = value,
            "args" => self.args = value,
            "cwd" => self.cwd = value,
            "readme" => self.readme = value,
            _ => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DebugCommandsFile {
    pub version: i64,
    pub commands: Vec<DebugCommand>,
}

impl Default for DebugCommandsFile {
    fn default() -> Self {
        Self {
            version: 1,
            commands: Vec::new(),
        }
    }
}

/// The list from the file's text; entries without a name are skipped, ids are made up where missing.
pub fn parse_commands(json: &str) -> Result<DebugCommandsFile, String> {
    let data: Value =
        serde_json::from_str(json.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let mut taken = HashSet::new();
    let mut commands = Vec::new();
    for raw in data["commands"].as_array().into_iter().flatten() {
        if !raw.is_object() || text(raw, "name").trim().is_empty() {
            continue;
        }
        let group = text(raw, "group");
        let mut c = DebugCommand {
            group: if group.is_empty() {
                "General".into()
            } else {
                group
            },
            name: text(raw, "name"),
            ..Default::default()
        };
        for key in FIELDS {
            c.set_field(key, text(raw, key));
        }
        c.extra = raw
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(k, _)| !["id", "group", "name"].contains(&k.as_str()))
            .filter(|(k, v)| !FIELDS.contains(&k.as_str()) || !v.is_string())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let base = text(raw, "id");
        c.id = unique_id(if base.is_empty() { &c.name } else { &base }, &mut taken);
        commands.push(c);
    }
    Ok(DebugCommandsFile {
        version: data["version"].as_i64().unwrap_or(1),
        commands,
    })
}

/// The file as Code Designer writes it: two-space JSON, empty fields left out.
pub fn serialize_commands(file: &DebugCommandsFile) -> String {
    let commands: Vec<Value> = file
        .commands
        .iter()
        .map(|c| {
            let mut out = Map::new();
            out.insert("id".into(), json!(c.id));
            out.insert("group".into(), json!(c.group));
            out.insert("name".into(), json!(c.name));
            for key in FIELDS {
                let v = c.field(key);
                if !v.trim().is_empty() {
                    out.insert(key.into(), json!(v));
                }
            }
            for (key, v) in &c.extra {
                out.entry(key.clone()).or_insert_with(|| v.clone());
            }
            Value::Object(out)
        })
        .collect();
    let version = if file.version == 0 { 1 } else { file.version };
    let mut text =
        serde_json::to_string_pretty(&json!({ "version": version, "commands": commands }))
            .unwrap_or_default();
    text.push('\n');
    text
}

/// An id made from `base` ("Add bots" → "add-bots"), with a number added if `taken` has it.
pub fn unique_id(base: &str, taken: &mut HashSet<String>) -> String {
    let mut slug = String::new();
    for ch in base.to_lowercase().chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            slug.push(ch);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "command" } else { slug };
    let mut id = slug.to_owned();
    let mut k = 2;
    while taken.contains(&id) {
        id = format!("{slug}-{k}");
        k += 1;
    }
    taken.insert(id.clone());
    id
}

/// The command line typed into the terminal: `interpreter script args` (the script quoted if it has spaces), or
/// just the args when there is no script.
pub fn command_line(c: &DebugCommand) -> String {
    let script = c.script.trim();
    let args = c.args.trim();
    if script.is_empty() {
        return args.to_owned();
    }
    let quoted = if script.chars().any(char::is_whitespace) {
        format!("\"{script}\"")
    } else {
        script.to_owned()
    };
    [c.interpreter.trim(), &quoted, args]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Commands by group, groups in the order they first appear.
pub fn group_commands(commands: &[DebugCommand]) -> Vec<(String, Vec<DebugCommand>)> {
    let mut groups: Vec<(String, Vec<DebugCommand>)> = Vec::new();
    for c in commands {
        match groups.iter_mut().find(|(g, _)| *g == c.group) {
            Some((_, list)) => list.push(c.clone()),
            None => groups.push((c.group.clone(), vec![c.clone()])),
        }
    }
    groups
}

/// Whether a command matches a search: every word in its name, group, description, command line or help.
pub fn matches(c: &DebugCommand, search: &str) -> bool {
    let hay = format!(
        "{} {} {} {} {}",
        c.name,
        c.group,
        c.description,
        command_line(c),
        c.readme
    )
    .to_lowercase();
    search
        .to_lowercase()
        .split_whitespace()
        .all(|word| hay.contains(word))
}

// ── Categories ───────────────────────────────────────────────────────────────

/// A category of the table of contents: a group, or the first part of several groups' names.
#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    /// The full path, e.g. "SOCOM II" or "SOCOM II · Bots".
    pub path: String,
    /// Its last part, e.g. "Bots".
    pub name: String,
    /// Commands in it and under it.
    pub count: usize,
    pub children: Vec<Category>,
}

/// Whether a command is in `category` or under it ("" is every command).
pub fn in_category(c: &DebugCommand, category: &str) -> bool {
    category.is_empty()
        || c.group == category
        || c.group.starts_with(&format!("{category}{GROUP_SEPARATOR}"))
}

/// The groups as a tree, in the order they first appear.
pub fn category_tree(commands: &[DebugCommand]) -> Vec<Category> {
    let mut root = Category {
        path: String::new(),
        name: String::new(),
        count: 0,
        children: Vec::new(),
    };
    for c in commands {
        let parts: Vec<&str> = c
            .group
            .split(GROUP_SEPARATOR)
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        let mut node = &mut root;
        node.count += 1;
        for i in 0..parts.len() {
            let path = parts[..=i].join(GROUP_SEPARATOR);
            let at = match node.children.iter().position(|x| x.path == path) {
                Some(at) => at,
                None => {
                    node.children.push(Category {
                        path,
                        name: parts[i].to_owned(),
                        count: 0,
                        children: Vec::new(),
                    });
                    node.children.len() - 1
                }
            };
            node = &mut node.children[at];
            node.count += 1;
        }
    }
    root.children
}

// ── Command-line highlighting ────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Program,
    Path,
    Subcommand,
    Flag,
    Param,
    String,
    Number,
    Variable,
    Operator,
    Text,
    Space,
}

const OPERATORS: [&str; 6] = ["&&", "||", ";", "|", ">", "<"];
const AMP: &str = "&";

fn is_path(s: &str) -> bool {
    if s.contains('/') || s.contains('\\') {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    [
        ".py", ".ps1", ".sh", ".bat", ".cmd", ".exe", ".js", ".ts", ".json", ".bin", ".elf", ".iso",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

fn is_number(s: &str) -> bool {
    let t = s.strip_prefix('-').unwrap_or(s);
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return !hex.is_empty() && hex.chars().all(|c| c.is_ascii_hexdigit());
    }
    let mut parts = t.splitn(2, '.');
    let whole = parts.next().unwrap_or("");
    let frac = parts.next();
    !whole.is_empty()
        && whole.chars().all(|c| c.is_ascii_digit())
        && frac.is_none_or(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_digit()))
}

fn operator_at(line: &str, i: usize) -> Option<&'static str> {
    OPERATORS
        .iter()
        .copied()
        .chain([AMP])
        .find(|o| line[i..].starts_with(o))
}

/// A command line in coloured pieces, for the cards: each statement's program, script paths, the script's
/// subcommand, flags, `name=value` parameters, quoted strings, numbers, `$variables` and the operators between
/// statements. Joined back together, the pieces are the line.
pub fn highlight_command(line: &str) -> Vec<(TokenKind, String)> {
    #[derive(PartialEq)]
    enum Expect {
        Program,
        Subcommand,
        Args,
    }
    let mut tokens: Vec<(TokenKind, String)> = Vec::new();
    let push = |tokens: &mut Vec<(TokenKind, String)>, kind, text: &str| {
        if !text.is_empty() {
            tokens.push((kind, text.to_owned()));
        }
    };
    let value_kind = |v: &str| {
        if is_number(v) {
            TokenKind::Number
        } else {
            TokenKind::String
        }
    };
    let mut expect = Expect::Program;
    let mut i = 0;
    while i < line.len() {
        let ch = line[i..].chars().next().unwrap_or(' ');
        if ch.is_whitespace() {
            let end = line[i..]
                .find(|c: char| !c.is_whitespace())
                .map(|e| i + e)
                .unwrap_or(line.len());
            push(&mut tokens, TokenKind::Space, &line[i..end]);
            i = end;
            continue;
        }
        if let Some(op) = operator_at(line, i) {
            push(&mut tokens, TokenKind::Operator, op);
            i += op.len();
            expect = Expect::Program;
            continue;
        }
        if ch == '"' || ch == '\'' {
            let close = line[i + 1..].find(ch).map(|e| i + 1 + e);
            let end = close.map(|c| c + 1).unwrap_or(line.len());
            let text = &line[i..end];
            let inner = text[1..].trim_end_matches(ch);
            if expect == Expect::Program {
                push(
                    &mut tokens,
                    if is_path(inner) {
                        TokenKind::Path
                    } else {
                        TokenKind::Program
                    },
                    text,
                );
                expect = Expect::Subcommand;
            } else if is_path(inner) && expect != Expect::Args {
                push(&mut tokens, TokenKind::Path, text);
                expect = Expect::Subcommand;
            } else {
                push(&mut tokens, TokenKind::String, text);
            }
            i = end;
            continue;
        }
        let mut j = i;
        while j < line.len() {
            let c = line[j..].chars().next().unwrap_or(' ');
            if c.is_whitespace() || c == '"' || c == '\'' || operator_at(line, j).is_some() {
                break;
            }
            j += c.len_utf8();
        }
        let word = &line[i..j];
        i = j;
        if word.starts_with('$') {
            push(&mut tokens, TokenKind::Variable, word);
            expect = Expect::Args;
            continue;
        }
        if expect == Expect::Program {
            push(
                &mut tokens,
                if is_path(word) {
                    TokenKind::Path
                } else {
                    TokenKind::Program
                },
                word,
            );
            expect = Expect::Subcommand;
            continue;
        }
        if word == "=" {
            push(&mut tokens, TokenKind::Operator, word);
            continue;
        }
        let flag = (word.starts_with("--")
            && word[2..].starts_with(|c: char| c.is_ascii_alphabetic()))
            || (word.starts_with('-') && word[1..].starts_with(|c: char| c.is_ascii_alphabetic()));
        if flag {
            match word.find('=') {
                Some(eq) if eq > 0 => {
                    push(&mut tokens, TokenKind::Flag, &word[..eq]);
                    push(&mut tokens, TokenKind::Operator, "=");
                    let v = &word[eq + 1..];
                    push(&mut tokens, value_kind(v), v);
                }
                _ => push(&mut tokens, TokenKind::Flag, word),
            }
            continue;
        }
        if is_path(word) && expect != Expect::Args {
            push(&mut tokens, TokenKind::Path, word);
            expect = Expect::Subcommand;
            continue;
        }
        if let Some(eq) = word.find('=').filter(|&eq| eq > 0) {
            let name = &word[..eq];
            if name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
            {
                push(&mut tokens, TokenKind::Param, name);
                push(&mut tokens, TokenKind::Operator, "=");
                let v = &word[eq + 1..];
                push(&mut tokens, value_kind(v), v);
                continue;
            }
        }
        if is_number(word) {
            push(&mut tokens, TokenKind::Number, word);
            continue;
        }
        if expect == Expect::Subcommand {
            push(&mut tokens, TokenKind::Subcommand, word);
            expect = Expect::Args;
            continue;
        }
        push(
            &mut tokens,
            if is_path(word) {
                TokenKind::Path
            } else {
                TokenKind::Text
            },
            word,
        );
    }
    tokens
}

// ── Import ───────────────────────────────────────────────────────────────────

fn same(a: &DebugCommand, b: &DebugCommand) -> bool {
    ["group", "name"]
        .into_iter()
        .chain(FIELDS)
        .all(|k| a.field(k).trim() == b.field(k).trim())
}

/// `incoming` added to `existing`: a command already there (every field the same) is skipped; one whose id is
/// taken by a different command gets a new id. Returns the list and how many were added and skipped.
pub fn merge_commands(
    existing: &[DebugCommand],
    incoming: &[DebugCommand],
) -> (Vec<DebugCommand>, usize, usize) {
    let mut commands = existing.to_vec();
    let mut taken: HashSet<String> = existing.iter().map(|c| c.id.clone()).collect();
    let (mut added, mut skipped) = (0, 0);
    for c in incoming {
        if commands.iter().any(|x| same(x, c)) {
            skipped += 1;
            continue;
        }
        let id = if taken.contains(&c.id) {
            unique_id(if c.id.is_empty() { &c.name } else { &c.id }, &mut taken)
        } else {
            taken.insert(c.id.clone());
            c.id.clone()
        };
        commands.push(DebugCommand { id, ..c.clone() });
        added += 1;
    }
    (commands, added, skipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"{
  "version": 2,
  "commands": [
    { "id": "add-bots", "group": "SOCOM II · Bots", "name": "Add bots", "interpreter": "python",
      "script": "SOCOM2/bots/socom_bots.py", "args": "add 1 5", "readme": "SOCOM2/README.md#bots" },
    { "group": "SOCOM II · Bots", "name": "Add bots" },
    { "name": "Lobby chat", "group": "SOCOM II · Lobby", "args": "curl \"http://127.0.0.1:10090/chat?text=hi\"" },
    { "group": "Ignored, no name" },
    { "name": "Plain", "script": "My Tools/x.py", "interpreter": "python" }
  ]
}"#;

    #[test]
    fn keeps_the_fields_it_does_not_know() {
        let f = parse_commands(
            r#"{"version":2,"commands":[{"name":"A","group":"G","hotkey":"F5","args":["x"]}]}"#,
        )
        .unwrap();
        let again: Value = serde_json::from_str(&serialize_commands(&f)).unwrap();
        let c = &again["commands"][0];
        assert_eq!((&c["hotkey"], &c["args"]), (&json!("F5"), &json!(["x"])));
    }

    #[test]
    fn reads_and_writes_code_designers_file() {
        let f = parse_commands(FILE).unwrap();
        assert_eq!(f.version, 2);
        let ids: Vec<&str> = f.commands.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["add-bots", "add-bots-2", "lobby-chat", "plain"]);
        assert_eq!(f.commands[3].group, "General");
        let again = parse_commands(&serialize_commands(&f)).unwrap();
        assert_eq!(again, f);
        assert!(!serialize_commands(&f).contains("\"description\""));
    }

    #[test]
    fn builds_the_command_line_and_its_categories() {
        let f = parse_commands(FILE).unwrap();
        assert_eq!(
            command_line(&f.commands[0]),
            "python SOCOM2/bots/socom_bots.py add 1 5"
        );
        assert_eq!(command_line(&f.commands[3]), "python \"My Tools/x.py\"");
        let tree = category_tree(&f.commands);
        assert_eq!(tree.len(), 2);
        assert_eq!((tree[0].path.as_str(), tree[0].count), ("SOCOM II", 3));
        let names: Vec<&str> = tree[0].children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["Bots", "Lobby"]);
        assert!(in_category(&f.commands[0], "SOCOM II"));
        assert!(!in_category(&f.commands[0], "SOCOM"));
        assert!(matches(&f.commands[0], "bots ADD"));
        assert!(!matches(&f.commands[0], "lobby"));
    }

    #[test]
    fn colours_a_command_line_and_keeps_its_text() {
        let line =
            "python SOCOM2/bots/socom_bots.py add --count=5 room=0x44 \"US EAST\" && echo $HOME";
        let t = highlight_command(line);
        assert_eq!(t.iter().map(|(_, s)| s.as_str()).collect::<String>(), line);
        let kind = |s: &str| t.iter().find(|(_, x)| x == s).map(|(k, _)| *k);
        assert_eq!(kind("python"), Some(TokenKind::Program));
        assert_eq!(kind("SOCOM2/bots/socom_bots.py"), Some(TokenKind::Path));
        assert_eq!(kind("add"), Some(TokenKind::Subcommand));
        assert_eq!(kind("--count"), Some(TokenKind::Flag));
        assert_eq!(kind("5"), Some(TokenKind::Number));
        assert_eq!(kind("room"), Some(TokenKind::Param));
        assert_eq!(kind("0x44"), Some(TokenKind::Number));
        assert_eq!(kind("\"US EAST\""), Some(TokenKind::String));
        assert_eq!(kind("&&"), Some(TokenKind::Operator));
        assert_eq!(kind("echo"), Some(TokenKind::Program));
        assert_eq!(kind("$HOME"), Some(TokenKind::Variable));
    }

    #[test]
    fn imports_without_repeating_commands() {
        let f = parse_commands(FILE).unwrap();
        let mut other = f.commands[0].clone();
        other.args = "add 2 8".into();
        let (list, added, skipped) = merge_commands(&f.commands, &[f.commands[2].clone(), other]);
        assert_eq!((added, skipped), (1, 1));
        assert_eq!(list.last().unwrap().id, "add-bots-3");
    }
}
