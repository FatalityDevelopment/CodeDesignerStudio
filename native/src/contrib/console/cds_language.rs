//! Code Designer Script in the editor (`web/src/contrib/console/cdsLanguage.ts`, `cdsEditor.ts`): `.cds` files are
//! highlighted as Code Designer colours CDS, checked by the emulator's own compiler a moment after typing stops
//! (errors and warnings under the text), and compiled (CDS: Compile, the codes to the CDS output) or applied to the
//! running game (CDS: Apply: the codes as one cheat in the engine, the script's breakpoints and watchpoints set,
//! its asserts checked first). With Live Patch on, saving a .cds file applies it.

use std::{ops::Range, path::PathBuf, rc::Rc};

use gpui_kit::{
    App, AsyncApp, Context, HighlightStyle, SharedString, Window,
    component::input::{
        EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope,
    },
};
use serde_json::Value;

use super::{
    cdp::{self, pb},
    cheats::{self, CdsResult},
    consoles::{Dialect, PREPROCESSOR, PS2, dialect, script_console},
    target,
};
use crate::platform::{
    code_colors::{self, Role, Token},
    commands::{self, Command},
    configuration,
    contributions::{self, TextLanguage, TextProblem},
    output,
};

pub const CHANNEL: &str = "CDS";

// ── Highlighting ────────────────────────────────────────────────────────────

/// The highlight names of a text, as byte ranges (the theme's names: keyword, comment, string, number...).
pub fn tokens(text: &str, dialect: &Dialect) -> Vec<(Range<usize>, &'static str)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut line_start = true;
    let word_char = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'.';
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'\n' {
            line_start = true;
            i += 1;
            continue;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        // Comments: /* */, //, ; and #.
        if c == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let end = text[i + 2..]
                .find("*/")
                .map(|e| i + 2 + e + 2)
                .unwrap_or(bytes.len());
            out.push((start..end, "comment"));
            i = end;
            continue;
        }
        // `#` starts a comment, except in ARM code, where it starts an immediate (`mov r0, #1`).
        if (c == b'/' && bytes.get(i + 1) == Some(&b'/'))
            || c == b';'
            || c == b'#' && dialect.console != "nds"
        {
            let end = text[i..].find('\n').map(|e| i + e).unwrap_or(bytes.len());
            out.push((start..end, "comment"));
            i = end;
            continue;
        }
        if c == b'"' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] != b'"' && bytes[j] != b'\n' {
                if bytes[j] == b'\\' {
                    j += 1;
                }
                j += 1;
            }
            let end = (j + 1).min(bytes.len());
            out.push((start..end, "string"));
            i = end;
            continue;
        }
        // $hex and $register.
        if c == b'$' {
            let mut j = i + 1;
            while j < bytes.len() && word_char(bytes[j]) {
                j += 1;
            }
            let word = &text[i + 1..j];
            let kind = if dialect.dollar_registers && dialect.registers.contains(&word)
                || dialect.dollar_registers
                    && word.starts_with('f')
                    && word[1..].chars().all(|c| c.is_ascii_digit())
                    && word.len() > 1
            {
                "variable"
            } else {
                "number"
            };
            out.push((start..j, kind));
            i = j.max(i + 1);
            line_start = false;
            continue;
        }
        // :label references.
        if c == b':'
            && bytes
                .get(i + 1)
                .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
        {
            let mut j = i + 1;
            while j < bytes.len() && word_char(bytes[j]) {
                j += 1;
            }
            out.push((start..j, "type"));
            i = j;
            line_start = false;
            continue;
        }
        if c.is_ascii_alphanumeric() || c == b'_' {
            let mut j = i;
            while j < bytes.len() && word_char(bytes[j]) {
                j += 1;
            }
            let word = &text[i..j];
            let lower = word.to_ascii_lowercase();
            // A label definition: `name:` first on its line.
            let label = line_start && bytes.get(j) == Some(&b':');
            let is_hex = word.len() >= 2
                && word.chars().all(|c| c.is_ascii_hexdigit())
                && word.chars().any(|c| c.is_ascii_digit());
            let kind = if label {
                Some("type")
            } else if lower.starts_with("0x")
                || is_hex && word.len() == 8
                || word.chars().all(|c| c.is_ascii_digit())
            {
                Some("number")
            } else if dialect.directives.contains(&lower.as_str())
                || PREPROCESSOR.contains(&lower.as_str())
            {
                Some("keyword")
            } else if is_mnemonic(dialect, &lower) {
                Some("function")
            } else if dialect.registers.contains(&lower.as_str()) {
                Some("variable")
            } else if lower == "hi" || lower == "lo" {
                Some("keyword")
            } else {
                None
            };
            if let Some(kind) = kind {
                out.push((i..j + usize::from(label), kind));
            }
            i = j;
            line_start = false;
            continue;
        }
        line_start = false;
        i += 1;
    }
    out
}

/// Whether a word (lower case) is one of the dialect's instructions. ARM's may carry a condition code
/// (`bne`, `addeq`, `movsne`), which the dialect's list leaves out.
fn is_mnemonic(dialect: &Dialect, word: &str) -> bool {
    let known = |w: &str| dialect.mnemonics.contains(&w);
    known(word)
        || dialect.console == "nds"
            && code_colors::ARM_CONDITIONS.iter().any(|c| {
                word.strip_suffix(c).is_some_and(|base| {
                    !base.is_empty() && (known(base) || base.strip_suffix('s').is_some_and(known))
                })
            })
}

/// A highlight name of `tokens`, with the text it covers, as the code colours every view shares see it: a register
/// by its role, an instruction as a branch or not, on this console.
pub fn code_token(name: &str, text: &str, console: &str) -> Token {
    match name {
        "comment" => Token::Comment,
        "string" => Token::String,
        "number" => Token::Number,
        "type" => Token::Label,
        // MIPS's product registers, which the Disassembly shows as registers.
        "keyword" if matches!(text.to_ascii_lowercase().as_str(), "hi" | "lo") => {
            Token::Register(Role::Special)
        }
        "keyword" => Token::Keyword,
        "function" if code_colors::is_branch(text, console) => Token::Branch,
        "function" => Token::Mnemonic,
        // Words listed with the registers that are none (x86's `dword ptr`) are plain, as in the Disassembly.
        "variable" => code_colors::register_role(text).map_or(Token::Text, Token::Register),
        _ => Token::Text,
    }
}

/// A script's tokens in the shared code colours' terms, so it is coloured as the Disassembly colours code: what the
/// script's own words leave out (other registers, commas and brackets, a number's sign, plain names) as it does.
pub fn code_tokens(text: &str, dialect: &Dialect) -> Vec<(Range<usize>, Token)> {
    let mut out = Vec::new();
    let mut at = 0;
    for (mut r, name) in tokens(text, dialect) {
        let token = code_token(name, &text[r.clone()], dialect.console);
        // `-16` is one number.
        if token == Token::Number && text[at..r.start].ends_with('-') {
            r.start -= 1;
        }
        between(text, at..r.start, &mut out);
        at = r.end;
        out.push((r, token));
    }
    between(text, at..text.len(), &mut out);
    out
}

/// The tokens of a stretch the script's words leave out.
fn between(text: &str, range: Range<usize>, out: &mut Vec<(Range<usize>, Token)>) {
    let part = &text[range.clone()];
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    let mut chars = part.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let mut end = i + c.len_utf8();
        let token = if word(c) {
            while let Some((k, _)) = chars.next_if(|(_, c)| word(*c)) {
                end = k + 1;
            }
            code_colors::register_role(&part[i..end]).map_or(Token::Text, Token::Register)
        } else if ",()[]+".contains(c) {
            Token::Punctuation
        } else if c.is_whitespace() {
            continue;
        } else {
            Token::Text
        };
        out.push((range.start + i..range.start + end, token));
    }
}

/// The tokens of a fenced code block (a chat reply's), when its language is Code Designer's: `cds`, a console's
/// assembly (`mips`, `arm`, `x86`), or plain `asm`, whose console its lines tell. Coloured with the shared code
/// colours, the block looks as the editor shows a `.cds` file and the Disassembly shows code. None for any other
/// language.
pub fn fence_tokens(lang: &str, code: &str) -> Option<Vec<(Range<usize>, Token)>> {
    let console = match lang.to_ascii_lowercase().as_str() {
        "cds" | "codedesigner" | "code-designer" | "asm" | "assembly" => assembly_console(code),
        "mips" | "mipsasm" | "mips-asm" | "ee" | "r5900" | "iop" | "r3000" | "ps2" => "ps2",
        "arm" | "armasm" | "arm-asm" | "arm9" | "arm7" | "thumb" | "nds" => "nds",
        "x86" | "x86asm" | "x86-asm" | "i386" | "nasm" | "masm" | "xbox" => "xbox",
        _ => return None,
    };
    Some(code_tokens(code, &dialect(console).unwrap_or(PS2)))
}

/// The console whose assembly a text is in: what its lines say (`script_console`), else the DS's when it names ARM's
/// numbered registers, which a listing shows without a word for the CPU.
fn assembly_console(code: &str) -> &'static str {
    let console = script_console(code, None);
    let arm = |w: &str| {
        w.strip_prefix('r')
            .and_then(|n| n.parse::<u8>().ok())
            .is_some_and(|n| n <= 15)
    };
    if console == "ps2"
        && code
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '$')
            .any(arm)
    {
        return "nds";
    }
    console
}

/// The fence name of a text's assembly (`mips`, `arm`, `x86`), for `fence_tokens` a line at a time.
pub fn assembly_of(code: &str) -> &'static str {
    match assembly_console(code) {
        "nds" => "arm",
        "xbox" => "x86",
        _ => "mips",
    }
}

/// The highlighter the editor asks for styles: the text tokenised again on each change (scripts are short).
struct CdsHighlighter {
    tokens: Vec<(Range<usize>, Token)>,
}

impl InputHighlighter for CdsHighlighter {
    fn language(&self) -> SharedString {
        "cds".into()
    }

    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        // The script's own dialect: its lines say which, else the connected console's.
        let text = text.to_string();
        let dialect = dialect(script_console(&text, Some(&cheats::console_id(cx)))).unwrap_or(PS2);
        self.tokens = code_tokens(&text, &dialect);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        // The shared code colours, not the editor theme's: a script looks as the Disassembly does.
        let palette = code_colors::current();
        let mut out = Vec::new();
        let mut at = range.start;
        for (r, token) in &self.tokens {
            if r.end <= range.start || r.start >= range.end {
                continue;
            }
            let start = r.start.max(range.start);
            let end = r.end.min(range.end);
            if start > at {
                out.push((at..start, HighlightStyle::default()));
            }
            let colour = palette.get(*token);
            out.push((
                start..end,
                HighlightStyle {
                    color: Some(colour.into()),
                    ..Default::default()
                },
            ));
            at = end;
        }
        if at < range.end {
            out.push((at..range.end, HighlightStyle::default()));
        }
        out
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

// ── Checking, compiling, applying ───────────────────────────────────────────

/// Problems in editor terms: 0-based lines; from the column to the end of the token there (the whole line from
/// column 1), as the web build marks them.
pub fn problems(r: &CdsResult, text: &str) -> Vec<TextProblem> {
    let lines: Vec<&str> = text.lines().collect();
    r.diagnostics
        .iter()
        .filter(|d| (d.line as usize) <= lines.len().max(1))
        .map(|d| {
            let line = lines
                .get(d.line.saturating_sub(1) as usize)
                .copied()
                .unwrap_or("");
            let chars: Vec<char> = line.chars().collect();
            let (start, end) = if d.column > 1 {
                let start = (d.column - 1) as usize;
                let len = chars
                    .iter()
                    .skip(start)
                    .take_while(|c| !c.is_whitespace() && !",()[]".contains(**c))
                    .count()
                    .max(1);
                (start, start + len)
            } else {
                let indent = chars.iter().take_while(|c| c.is_whitespace()).count();
                (indent, chars.len().max(indent + 1))
            };
            TextProblem {
                line: d.line.saturating_sub(1),
                start: start as u32,
                end: end as u32,
                error: d.error,
                message: d.message.clone().into(),
            }
        })
        .collect()
}

/// Compiles `source` from `path` (its includes are found from its folder), off the UI thread.
fn compile_file(
    cx: &mut App,
    source: String,
    path: Option<PathBuf>,
    done: impl FnOnce(Result<(CdsResult, Value), String>, &mut App) + 'static,
) {
    let console = super::consoles::script_console(&source, Some(&cheats::console_id(cx)));
    let Some(program) = cheats::compiler_program(cx, console) else {
        done(
            Err(format!(
                "No {console} emulator to compile with: set its path in Consoles, or add a launch configuration."
            )),
            cx,
        );
        return;
    };
    let dir = path
        .as_ref()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let task = cx
        .background_executor()
        .spawn(async move { cheats::run_cds_json(&program, &source, dir.as_deref()) });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await.map(|v| (cheats::parse_result(&v), v));
        cx.update(|cx| done(result, cx));
    })
    .detach();
}

/// The open .cds file: its text and path.
fn active_script(cx: &App) -> Option<(String, Option<PathBuf>)> {
    let editor = crate::contrib::files::active_text_editor(cx)?;
    let e = editor.read(cx);
    if e.language != "cds" {
        return None;
    }
    Some((e.state.read(cx).value().to_string(), e.path.clone()))
}

fn name_of(path: &Option<PathBuf>) -> String {
    path.as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "script".into())
}

/// The compile as output text: diagnostics, then the codes.
fn result_text(name: &str, r: &CdsResult) -> String {
    let errors = r.diagnostics.iter().filter(|d| d.error).count();
    let mut lines = vec![format!(
        "{name}: {}; {errors} errors, {} warnings",
        cheats::plural(r.codes.len(), "code"),
        r.diagnostics.len() - errors
    )];
    for d in &r.diagnostics {
        lines.push(format!(
            "  {}:{} {}: {}",
            d.line,
            d.column,
            if d.error { "error" } else { "warning" },
            d.message
        ));
    }
    lines.push(r.codes_text());
    lines.join("\n")
}

fn compile_command(cx: &mut App) {
    let Some((source, path)) = active_script(cx) else {
        output::append(cx, CHANNEL, "Open a .cds file to compile it.");
        return;
    };
    let name = name_of(&path);
    compile_file(cx, source, path, move |result, cx| {
        let text = match result {
            Ok((r, _)) => result_text(&name, &r),
            Err(e) => format!("{name}: {e}"),
        };
        for line in text.lines() {
            output::append(cx, CHANNEL, line.to_owned());
        }
        show_output(cx);
    });
}

/// Applying a script: its asserts checked first (memory as the script expects), then its codes as one cheat in the
/// engine, its breakpoints and watchpoints set, and its log lines shown.
fn apply_command(cx: &mut App) {
    let Some((source, path)) = active_script(cx) else {
        output::append(cx, CHANNEL, "Open a .cds file to apply it.");
        return;
    };
    apply_script(cx, source, path, false);
}

/// Whether saving a .cds file applies it to the running game.
pub const LIVE_PATCH: &str = "cds.livePatchOnSave";

fn toggle_live_patch(cx: &mut App) {
    let on = !configuration::get_bool(cx, LIVE_PATCH);
    configuration::update(cx, LIVE_PATCH, serde_json::Value::Bool(on));
    output::append(
        cx,
        CHANNEL,
        if on {
            "Live Patch is on: saving a .cds file applies it to the running game."
        } else {
            "Live Patch is off."
        },
    );
}

/// A saved .cds file, applied when Live Patch is on and a game runs. Breakpoints and watchpoints are left to Apply,
/// so saving again does not set them twice; the output comes forward only when something went wrong.
fn saved(source: String, path: PathBuf, cx: &mut App) {
    if configuration::get_bool(cx, LIVE_PATCH) && target::is_connected(cx) {
        apply_script(cx, source, Some(path), true);
    }
}

/// Applies a script (see `apply_command`); `live` is a save under Live Patch.
fn apply_script(cx: &mut App, source: String, path: Option<PathBuf>, live: bool) {
    if !target::is_connected(cx) {
        output::append(
            cx,
            CHANNEL,
            "Start or attach to an emulator to apply a script.",
        );
        show_output(cx);
        return;
    }
    let name = name_of(&path);
    let source_text = source.clone();
    compile_file(cx, source, path, move |result, cx| {
        let (r, raw) = match result {
            Ok(x) => x,
            Err(e) => {
                output::append(cx, CHANNEL, format!("{name}: {e}"));
                show_output(cx);
                return;
            }
        };
        if r.errors {
            output::append(cx, CHANNEL, result_text(&name, &r));
            output::append(
                cx,
                CHANNEL,
                format!("{name} has errors and was not applied."),
            );
            show_output(cx);
            return;
        }
        let plan = Plan::of(&raw);
        let plan_marks = Plan::of(&raw);
        let cdp = target::connection(cx);
        // The script's dialect: its codes' format, and the CPU it is applied to.
        let dialect = super::consoles::dialect(super::consoles::script_console(
            &source_text,
            Some(&cheats::console_id(cx)),
        ))
        .unwrap_or(super::consoles::PS2);
        let cpu = target::description(cx)
            .and_then(|d| {
                d.cpus
                    .iter()
                    .find(|c| c.id == dialect.cpu)
                    .map(|c| c.id.clone())
            })
            .or_else(|| target::step_cpu(cx))
            .unwrap_or_else(|| dialect.cpu.into());
        let space = target::description(cx)
            .and_then(|d| {
                d.cpus
                    .iter()
                    .find(|c| c.id == cpu)
                    .map(|c| c.code_space.clone())
            })
            .unwrap_or_else(|| "ee".into());
        let codes = r.code_list();
        let cheat_name = format!("cds: {name}");
        let format = dialect.format.to_owned();
        let (mark_cpu, mark_space) = (cpu.clone(), space.clone());
        let Some(cdp) = cdp else { return };
        let task = cdp::run(async move {
            let mut lines: Vec<String> = Vec::new();
            for a in &plan.asserts {
                let found = cdp
                    .memory_client()
                    .read(pb::ReadMemoryRequest {
                        range: Some(pb::AddressRange {
                            space: space.clone(),
                            address: a.address,
                            length: 4,
                        }),
                        peek: true,
                    })
                    .await?
                    .into_inner()
                    .data;
                let value = u32::from_le_bytes([
                    *found.first().unwrap_or(&0),
                    *found.get(1).unwrap_or(&0),
                    *found.get(2).unwrap_or(&0),
                    *found.get(3).unwrap_or(&0),
                ]);
                if !a.holds(value) {
                    lines.push(format!(
                        "line {}: assert failed: mem[{:08X}] is {value:08X}, not {} {:08X}. Nothing was applied.",
                        a.line, a.address, a.op, a.value
                    ));
                    return Ok(tonic::Response::new(lines));
                }
            }
            let mut cheats = cdp.cheats_client();
            let _ = cheats
                .remove(pb::RemoveCheatRequest {
                    id: cheat_name.clone(),
                })
                .await;
            if !codes.is_empty() {
                cheats
                    .add(pb::AddCheatRequest {
                        cheat: Some(pb::Cheat {
                            id: String::new(),
                            name: cheat_name.clone(),
                            format: format.clone(),
                            code: codes
                                .iter()
                                .map(cheats::code_text)
                                .collect::<Vec<_>>()
                                .join("\n"),
                            enabled: true,
                        }),
                    })
                    .await?;
                lines.push(format!(
                    "The cheat engine applies {} every frame (as \"{cheat_name}\").",
                    cheats::plural(codes.len(), "code")
                ));
            }
            for (address, line) in &plan.breakpoints {
                lines.push(format!("line {line}: breakpoint at {address:08X}"));
            }
            for (address, size, access, line) in &plan.watchpoints {
                lines.push(format!(
                    "line {line}: watchpoint ({access}) at {address:08X}, {size} bytes"
                ));
            }
            lines.extend(plan.logs.iter().cloned());
            Ok(tonic::Response::new(lines))
        });
        cx.spawn(async move |cx: &mut AsyncApp| {
            let result = task.await;
            cx.update(|cx| {
                let applied = matches!(&result, Ok(Ok(r)) if !r.get_ref().iter().any(|l| l.contains("assert failed")));
                if applied && !live {
                    for (address, _) in &plan_marks.breakpoints {
                        target::add_breakpoint(mark_cpu.clone(), *address, cx);
                    }
                    for (address, size, access, _) in &plan_marks.watchpoints {
                        let kind = match access.as_str() {
                            "read" => pb::BreakpointKind::Read,
                            "readwrite" => pb::BreakpointKind::Access,
                            _ => pb::BreakpointKind::Write,
                        };
                        target::add_watchpoint(mark_cpu.clone(), mark_space.clone(), *address, *size, kind, cx);
                    }
                }
                let lines = match result {
                    Ok(Ok(r)) if live => {
                        let mut lines: Vec<String> = r
                            .into_inner()
                            .into_iter()
                            .filter(|l| !l.starts_with("line ") || l.contains("assert failed"))
                            .collect();
                        lines.insert(0, format!("Live Patch: saved {name}."));
                        lines
                    }
                    Ok(Ok(r)) => r.into_inner(),
                    Ok(Err(s)) => vec![format!("{name}: {}", cdp::describe(&s))],
                    Err(e) => vec![format!("{name}: {e}")],
                };
                for l in lines {
                    output::append(cx, CHANNEL, l);
                }
                if !live || !applied {
                    show_output(cx);
                }
            });
        })
        .detach();
    });
}

/// Brings the CDS output channel forward.
fn show_output(cx: &mut App) {
    crate::base::storage::set("output.channel", CHANNEL);
    crate::workbench::update(cx, |wb, cx| wb.show_panel_container("output", cx));
}

struct Assert {
    address: u64,
    op: &'static str,
    value: u32,
    line: u64,
}

impl Assert {
    fn holds(&self, found: u32) -> bool {
        match self.op {
            "==" => found == self.value,
            "!=" => found != self.value,
            "<" => found < self.value,
            ">" => found > self.value,
            _ => true,
        }
    }
}

/// What applying a script does besides its codes (its sidecars).
#[derive(Default)]
struct Plan {
    asserts: Vec<Assert>,
    breakpoints: Vec<(u64, u64)>,
    /// Address, size, access, line.
    watchpoints: Vec<(u64, u64, String, u64)>,
    logs: Vec<String>,
}

impl Plan {
    fn of(raw: &Value) -> Plan {
        let mut plan = Plan::default();
        let hex = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .and_then(|s| u64::from_str_radix(s, 16).ok())
                .unwrap_or(0)
        };
        let num = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
        for s in raw
            .get("sidecars")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let line = num(s, "line");
            match s.get("kind").and_then(Value::as_str) {
                Some("assert") => plan.asserts.push(Assert {
                    address: hex(s, "address"),
                    op: match s.get("op").and_then(Value::as_str) {
                        Some("<") => "<",
                        Some(">") => ">",
                        Some("!=") => "!=",
                        Some("==") => "==",
                        _ if s.get("equal").and_then(Value::as_bool) == Some(false) => "!=",
                        _ => "==",
                    },
                    value: hex(s, "value") as u32,
                    line,
                }),
                Some("breakpoint") => plan.breakpoints.push((hex(s, "address"), line)),
                Some("watchpoint") => plan.watchpoints.push((
                    hex(s, "address"),
                    num(s, "size"),
                    s.get("access")
                        .and_then(Value::as_str)
                        .unwrap_or("write")
                        .to_owned(),
                    line,
                )),
                Some("log") => plan.logs.push(
                    s.get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                ),
                _ => {}
            }
        }
        plan
    }
}

pub fn activate(cx: &mut App) {
    contributions::register_text_language(
        cx,
        TextLanguage {
            extension: "cds",
            id: "cds",
            name: "Code Designer Script",
            highlighter: Rc::new(|language| {
                (language == "cds").then(|| {
                    Box::new(CdsHighlighter { tokens: Vec::new() }) as Box<dyn InputHighlighter>
                })
            }),
            check: Some(Rc::new(|text, path, cx, done| {
                let source = text.clone();
                compile_file(cx, source, path, move |result, cx| {
                    match result {
                        Ok((r, _)) => done(problems(&r, &text), cx),
                        // No compiler (no emulator set up yet): no marks, rather than a mark on every line.
                        Err(_) => done(Vec::new(), cx),
                    }
                });
            })),
            saved: Some(Rc::new(saved)),
        },
    );
    for command in [
        Command::new("cds.compile", "Compile", |_, cx| compile_command(cx)).category("CDS"),
        Command::new("cds.apply", "Apply to the Running Game", |_, cx| {
            apply_command(cx)
        })
        .category("CDS"),
        Command::new(
            "cds.toggleLivePatch",
            "Toggle Live Patch on Save",
            |_, cx| toggle_live_patch(cx),
        )
        .category("CDS"),
    ] {
        commands::register(cx, command);
    }
    configuration::register(
        cx,
        configuration::Section {
            id: "cds",
            title: "Code Designer Script",
            order: 5,
            parent: Some(crate::contrib::packs::EMULATORS_SECTION),
            settings: vec![configuration::Setting::new(
                LIVE_PATCH,
                configuration::Kind::Boolean,
                serde_json::json!(false),
                "Live Patch: each time you save a .cds file while a game runs, apply it (its asserts checked, its codes sent to the cheat engine), as CDS: Apply to the Running Game does. Its breakpoints and watchpoints are set only by Apply.",
            )],
        },
    );
    contributions::register_status_item(
        cx,
        contributions::StatusItem {
            id: "cds.livePatch",
            alignment: contributions::Alignment::Right,
            priority: 40,
            text: Rc::new(|cx| {
                configuration::get_bool(cx, LIVE_PATCH).then(|| "Live Patch".into())
            }),
            command: Some("cds.toggleLivePatch"),
            tooltip: Some("Saving a .cds file applies it to the running game. Click to turn off."),
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_a_ds_script_with_its_own_words() {
        let t = "address $02000000\nmov r0, #1\nthumb\n";
        let d = dialect(script_console(t, None)).unwrap();
        assert_eq!(d.console, "nds");
        let kinds: Vec<(&str, &str)> = tokens(t, &d)
            .iter()
            .map(|(r, k)| (&t[r.clone()], *k))
            .collect();
        assert_eq!(
            kinds,
            [
                ("address", "keyword"),
                ("$02000000", "number"),
                ("mov", "function"),
                ("r0", "variable"),
                ("1", "number"),
                ("thumb", "keyword")
            ]
        );
    }

    #[test]
    fn colours_a_chat_code_block_by_its_fence() {
        let at = |tokens: &[(Range<usize>, Token)], at: usize| {
            tokens.iter().find(|(r, _)| r.start == at).map(|(_, t)| *t)
        };
        // An ARM register is one in `arm`, not in `mips`; `#` starts an immediate there, a comment on the PS2.
        let arm = fence_tokens("arm", "mov r0, #1\nbne loop").unwrap();
        assert_eq!(at(&arm, 4), Some(Token::Register(Role::Argument)));
        assert_eq!(at(&arm, 11), Some(Token::Branch));
        let mips = fence_tokens("MIPS", "addiu sp, sp, -16 # frame\njal $00100000").unwrap();
        assert_eq!(at(&mips, 0), Some(Token::Mnemonic));
        assert_eq!(at(&mips, 6), Some(Token::Register(Role::Saved)));
        assert_eq!(at(&mips, 18), Some(Token::Comment));
        assert_eq!(at(&mips, 26), Some(Token::Branch));
        // Plain `asm` takes the console its lines tell.
        let x86 = fence_tokens("asm", "mov eax, dword ptr [ecx]").unwrap();
        assert_eq!(at(&x86, 4), Some(Token::Register(Role::Return)));
        assert!(fence_tokens("rust", "fn main() {}").is_none());
        // An ARM listing says so by its registers.
        assert_eq!(assembly_of("02000100  ldr r0, [r1, #4]"), "arm");
        assert_eq!(assembly_of("00100000  lw v0, 0(a0)"), "mips");
        assert_eq!(assembly_of("00010000  mov eax, [ecx]"), "x86");
    }

    #[test]
    fn colours_operands_exactly_as_the_disassembly() {
        let palette = code_colors::current();
        for (lang, op, operands) in [
            ("mips", "addiu", "sp, sp, -16"),
            ("mips", "lw", "v0, $0060(a0)"),
            ("mips", "lwc1", "f12, 0x20(s1)"),
            ("mips", "beq", "v0, zero, $00123478"),
            ("arm", "ldr", "r0, [r1, r2]"),
            ("arm", "add", "sp, sp, 0x10"),
            ("x86", "mov", "eax, dword ptr [ecx+0x8]"),
        ] {
            let code = format!("{op} {operands}");
            let tokens = fence_tokens(lang, &code).unwrap();
            let mut at = op.len() + 1;
            for (word, colour, _) in super::super::disassembly::operand_tokens(operands) {
                if !word.trim().is_empty() {
                    let here = tokens.iter().find(|(r, _)| r.contains(&at));
                    let ours = here.map(|(_, t)| palette.get(*t));
                    assert_eq!(ours, Some(colour), "{word} in {code}");
                }
                at += word.len();
            }
        }
        // The product registers are registers in a script too.
        let t = fence_tokens("cds", "mthi hi").unwrap();
        assert_eq!(t.last().unwrap().1, Token::Register(Role::Special));
    }

    #[test]
    fn highlights_cds_as_code_designer_colours_it() {
        let text = "// moon jump\nloop:\n  addiu v0, zero, 1\n  lw $t0, 0($sp)\nfreeze half $00347A52 = 03E7\nj :loop\n20123456 000003E8";
        let t = tokens(text, &PS2);
        let at = |s: &str| {
            let i = text.find(s).unwrap();
            t.iter().find(|(r, _)| r.start == i).map(|x| x.1)
        };
        assert_eq!(at("// moon"), Some("comment"));
        assert_eq!(at("loop:"), Some("type"));
        assert_eq!(at("addiu"), Some("function"));
        assert_eq!(at("v0"), Some("variable"));
        assert_eq!(at("$t0"), Some("variable"));
        assert_eq!(at("freeze"), Some("keyword"));
        assert_eq!(at("$00347A52"), Some("number"));
        assert_eq!(at(":loop"), Some("type"));
        assert_eq!(at("20123456"), Some("number"));
    }

    #[test]
    fn marks_the_token_a_diagnostic_points_at() {
        let r = cheats::parse_result(&serde_json::json!({
            "errors": true,
            "diagnostics": [
                {"severity":"error","line":2,"column":3,"message":"bad"},
                {"severity":"warning","line":1,"column":1,"message":"whole line"},
            ],
        }));
        let p = problems(&r, "  nop\n  bogus here");
        assert_eq!(
            (p[0].line, p[0].start, p[0].end, p[0].error),
            (1, 2, 7, true)
        );
        assert_eq!(
            (p[1].line, p[1].start, p[1].end, p[1].error),
            (0, 2, 5, false)
        );
    }
}
