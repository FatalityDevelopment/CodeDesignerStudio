//! The Disassembly editor, laid out and coloured as Code Designer Studio's (`disassemblyEditor.tsx` and the
//! `.cd` rules in `console.css`): a toolbar of Code Designer's tools (Regs, Debug Tools, Go To, Labels, Search,
//! Set PC, Back, PC, Hints), a hex strip over the line in focus, the listing (address, word, label, mnemonic,
//! operands, the emulator's hint comments) over the faint CodeDesigner logo, the CPU's registers docked on the
//! right and the debug tools (call stack, threads, breakpoints, watches, modules) below.
//!
//! A CPU's code as the emulator disassembles it (Code.Disassemble), following the program counter when paused.
//! Click the margin (or F9) to toggle a breakpoint, a branch target (or Enter) to go there, Back returns;
//! right-click for Run to Here and the rest; the wheel and the keys scroll, asking for the instructions before
//! the top line when scrolling up, so any ISA works.

use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc, time::Duration};

use gpui_kit::{
    AnyElement, App, AppContext, Bounds, ClickEvent, ClipboardItem, Context, Div, ElementId,
    Entity, FocusHandle, Focusable, Image, ImageFormat, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Render, Rgba, ScrollEvent, SharedString,
    Stateful, StatefulInteractiveElement, Styled, Subscription, Window, canvas,
    component::{
        input::{Input, InputEvent, InputState},
        menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div, img,
    prelude::FluentBuilder,
    px, rgb, rgba,
};

use super::{
    cdp::pb,
    disasm_search::{self as search, Mode},
    label_sets,
    labels::{self, label_address, label_text},
    target::{self, State},
};
use crate::{
    base::{
        icons::{self, Glyph, icon},
        storage,
    },
    platform::code_colors,
    theme,
};

pub const DISASSEMBLY: &str = "console.disassembly";

/// Where Disassembly should show next (a label's Go to): CPU, address, a serial.
#[derive(Default)]
struct Request(Option<(String, u64, u64)>);
impl gpui_kit::Global for Request {}

/// Opens Disassembly on `cpu` at `address`.
pub fn show(cpu: &str, address: u64, window: &mut Window, cx: &mut App) {
    let r = cx.default_global::<Request>();
    let serial = r.0.as_ref().map(|x| x.2 + 1).unwrap_or(1);
    r.0 = Some((cpu.to_owned(), address, serial));
    crate::platform::commands::execute("console.openDisassembly", window, cx);
}

/// How far past a label an address in a hint is still named by it ("sceCdRead+0x14"): data addresses further on
/// belong to something else more often than not.
const HINT_LABEL_REACH: u64 = 0x100;
const ROW: f32 = 20.;
/// The listing's font size and one character's width in it (Consolas advances 0.55 em).
const FONT: f32 = 12.5;
const CH: f32 = FONT * 0.55;
/// Bytes per hex strip row, and its rows.
const STRIP: u64 = 16;
const STRIP_ROWS: u64 = 3;

// ── Colours (`console.css`) ─────────────────────────────────────────────────

pub(super) fn c(hex: u32) -> Rgba {
    rgb(hex)
}

/// `.cd-toolbar`'s background: the editor background with 12% white.
pub(super) fn toolbar_bg() -> Rgba {
    c(0x3a3a3a)
}

/// `.cd-hex`'s background: the editor background with 6% white.
fn strip_bg() -> Rgba {
    c(0x2c2c2c)
}

/// `--vscode-editorWidget-background`: the register dock and debug tools.
pub(super) fn widget_bg() -> Rgba {
    c(0x252526)
}

pub(super) fn panel_border() -> Rgba {
    c(0x3e3e42)
}

/// A register name's colour by its role (`dis-reg-*`), in the code colours every view shares.
fn register_colour(name: &str) -> Option<Rgba> {
    code_colors::current().register(name)
}

/// Operand text as coloured runs (`operandTokens`): registers by role, numbers, punctuation, names. The bool marks
/// a number, which may be the branch target.
pub fn operand_tokens(operands: &str) -> Vec<(String, Rgba, bool)> {
    let palette = code_colors::current();
    let mut out = Vec::new();
    let chars: Vec<char> = operands.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let start = i;
        if ch == '$' || ch.is_ascii_alphabetic() || ch == '_' {
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '.')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let colour = register_colour(&word).unwrap_or(palette.text);
            out.push((word, colour, false));
        } else if ch.is_ascii_digit()
            || (ch == '-' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()))
        {
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_hexdigit() || chars[i] == 'x' || chars[i] == 'X')
            {
                i += 1;
            }
            out.push((chars[start..i].iter().collect(), palette.number, true));
        } else if ",()[]+".contains(ch) {
            i += 1;
            out.push((ch.to_string(), palette.punctuation, false));
        } else {
            i += 1;
            out.push((ch.to_string(), palette.text, false));
        }
    }
    out
}

/// A number as operands write it (`0x00081fc0`, `-5`, `12`).
fn number_value(text: &str) -> Option<i64> {
    let (neg, t) = text
        .strip_prefix('-')
        .map(|t| (true, t))
        .unwrap_or((false, text));
    let v = match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(h) => i64::from_str_radix(h, 16).ok()?,
        None => t.parse::<i64>().ok()?,
    };
    Some(if neg { -v } else { v })
}

/// How far a branch goes, in instructions of this size: "+7▼" (down), "-3▲" (up) (`branchDistance`).
pub fn branch_distance(from: u64, to: u64, size: u64) -> String {
    let count = (to as i64 - from as i64) / size.max(1) as i64;
    if count >= 0 {
        format!("+{count}▼")
    } else {
        format!("{count}▲")
    }
}

/// Whether the text after an address already names it ("0x04000240 VRAMCNT_A" names `VRAMCNT_A`).
fn names_next(next: &str, name: &str) -> bool {
    next.trim_start()
        .strip_prefix(name)
        .is_some_and(|rest| !rest.starts_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_'))
}

/// A hint comment as coloured runs (`commentTokens`): quoted strings, the [TAKEN] / [NOT TAKEN] markers, 8-digit
/// values (addresses when `is_address` says so), short offsets and arrows.
pub fn comment_tokens(text: &str, is_address: &dyn Fn(u64) -> bool) -> Vec<(String, Rgba)> {
    let mut out: Vec<(String, Rgba)> = Vec::new();
    let plain = c(0x737980);
    let push = |out: &mut Vec<(String, Rgba)>, t: &str, colour: Rgba| match out.last_mut() {
        Some((last, col)) if *col == colour && colour == plain => last.push_str(t),
        _ => out.push((t.to_owned(), colour)),
    };
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let rest = &text[i..];
        if let Some(after) = rest.strip_prefix('"') {
            let end = after.find('"').map(|e| e + 2).unwrap_or(rest.len());
            push(&mut out, &rest[..end], c(0x9cdcfe));
            i += end;
        } else if rest.starts_with("[NOT TAKEN]") {
            push(&mut out, "[NOT TAKEN]", c(0xf48771));
            i += 11;
        } else if rest.starts_with("[TAKEN]") {
            push(&mut out, "[TAKEN]", c(0x89d185));
            i += 7;
        } else if (rest.starts_with("0x") || rest.starts_with("0X"))
            && (i == 0 || !(b[i - 1] as char).is_ascii_alphanumeric())
            && rest[2..].starts_with(|ch: char| ch.is_ascii_hexdigit())
        {
            let digits = rest[2..]
                .chars()
                .take_while(|ch| ch.is_ascii_hexdigit())
                .count();
            let token = &rest[..2 + digits];
            let colour = if digits >= 8 {
                let value = u64::from_str_radix(&token[token.len() - 8..], 16).unwrap_or(0);
                if is_address(value) {
                    c(0xd4d4d4)
                } else {
                    c(0x6a9955)
                }
            } else {
                c(0xa8afb8)
            };
            push(&mut out, token, colour);
            i += token.len();
        } else if rest.starts_with('→') || rest.starts_with('←') {
            let len = rest.chars().next().map(char::len_utf8).unwrap_or(1);
            push(&mut out, &rest[..len], c(0x8b949e));
            i += len;
        } else {
            let len = rest.chars().next().map(char::len_utf8).unwrap_or(1);
            push(&mut out, &rest[..len], plain);
            i += len;
        }
    }
    out
}

/// Instruction sets whose instructions are any number of bytes long (`VARIABLE_LENGTH_ISA`): their bytes are never
/// one word.
pub(super) fn variable_length(isa: &str) -> bool {
    let isa = isa.to_ascii_lowercase();
    [
        "x86", "i386", "i486", "i586", "i686", "6502", "65c02", "65816", "z80", "sm83", "lr35902",
        "spc700",
    ]
    .iter()
    .any(|p| isa.starts_with(p))
}

/// An instruction's bytes as Code Designer shows them (`wordText`): one upper-case word in the CPU's byte order for
/// 2- or 4-byte instructions of a fixed-width instruction set, else the bytes in memory order.
fn word_text(bytes: &[u8], big_endian: bool, isa: &str) -> String {
    if (bytes.len() == 2 || bytes.len() == 4) && !variable_length(isa) {
        let mut ordered = bytes.to_vec();
        if !big_endian {
            ordered.reverse();
        }
        ordered.iter().map(|b| format!("{b:02X}")).collect()
    } else {
        bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A register value as Code Designer shows it (`groupedHex`): upper-case hex in 32-bit groups joined by '_'.
pub fn grouped_hex(hex: &str) -> String {
    let upper = hex.to_uppercase();
    if upper.len() <= 8 {
        return upper;
    }
    let mut groups = Vec::new();
    let mut end = upper.len();
    while end > 0 {
        let start = end.saturating_sub(8);
        groups.insert(0, upper[start..end].to_owned());
        end = start;
    }
    groups.join("_")
}

pub fn parse_address(text: &str) -> Option<u64> {
    let t = text.trim().replace('_', "");
    let t = t.trim_start_matches("0x").trim_start_matches("0X");
    (!t.is_empty() && t.len() <= 16)
        .then(|| u64::from_str_radix(t, 16).ok())
        .flatten()
}

/// Bytes as the instruction editor shows them (`bytesText`): one word in the CPU's byte order for a 4-byte
/// instruction of a fixed-width instruction set ("24020005"), else spaced bytes in memory order.
fn edit_bytes_text(bytes: &[u8], big_endian: bool, isa: &str) -> String {
    if bytes.len() == 4 && !variable_length(isa) {
        word_text(bytes, big_endian, isa)
    } else {
        bytes
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Bytes typed in the instruction editor (`parseBytes`): a word ("24020005", "0x24020005") or spaced bytes
/// ("05 00 02 24"). On variable-length code a run of hex digits is bytes in memory order ("8B4C2404"). None when
/// they are not hex.
fn parse_edit_bytes(text: &str, big_endian: bool, isa: &str) -> Option<Vec<u8>> {
    let t = text.trim();
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    if t.is_empty() {
        return None;
    }
    let byte = |p: &str| {
        (p.len() <= 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| u8::from_str_radix(p, 16).ok())
            .flatten()
    };
    if t.contains(char::is_whitespace) {
        return t.split_whitespace().map(byte).collect();
    }
    if !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    if variable_length(isa) {
        if !t.len().is_multiple_of(2) {
            return None;
        }
        return (0..t.len())
            .step_by(2)
            .map(|i| byte(&t[i..i + 2]))
            .collect();
    }
    if t.len() > 8 {
        return None;
    }
    let word = u32::from_str_radix(t, 16).ok()?;
    Some(if big_endian {
        word.to_be_bytes().to_vec()
    } else {
        word.to_le_bytes().to_vec()
    })
}

fn has_capability(cx: &App, capability: &str, cpu: Option<&str>) -> bool {
    let Some(d) = target::description(cx) else {
        return false;
    };
    if !d.capabilities.iter().any(|c| c == capability) {
        return false;
    }
    match cpu {
        None => true,
        Some(id) => d.cpus.iter().find(|c| c.id == id).is_some_and(|c| {
            c.capabilities.is_empty() || c.capabilities.iter().any(|x| x == capability)
        }),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Panel {
    GoTo,
    SetPc,
}

#[derive(Clone, Copy, PartialEq)]
enum Hints {
    Full,
    Addresses,
    Off,
}

impl Hints {
    fn wire(self) -> pb::HintLevel {
        match self {
            Hints::Full => pb::HintLevel::Full,
            Hints::Addresses => pb::HintLevel::Addresses,
            Hints::Off => pb::HintLevel::None,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Hints::Full => "Hints: Full",
            Hints::Addresses => "Hints: Addresses",
            Hints::Off => "Hints: Off",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Hints::Full => "full",
            Hints::Addresses => "addresses",
            Hints::Off => "off",
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    CallStack,
    Threads,
    Breakpoints,
    Watches,
    Modules,
}

impl Tab {
    fn key(self) -> &'static str {
        match self {
            Tab::CallStack => "callstack",
            Tab::Threads => "threads",
            Tab::Breakpoints => "breakpoints",
            Tab::Watches => "watches",
            Tab::Modules => "modules",
        }
    }
}

struct Strip {
    start: u64,
    bytes: Vec<u8>,
}

pub struct Disassembly {
    focus: FocusHandle,
    panel_input: Entity<InputState>,
    panel: Option<Panel>,
    // Search (Code Designer's search panel): its bar, mode and text, what it found, and the match shown.
    search_open: bool,
    search_mode: Mode,
    search_input: Entity<InputState>,
    search: Option<search::Running>,
    search_state: Option<search::State>,
    search_key: String,
    search_scope: String,
    search_at: Option<u64>,
    // The instruction editor (Code Designer's Address Editor, Edit): an instruction and its bytes, each filling the
    // other as it is typed, written to memory on Enter.
    edit_at: Option<u64>,
    edit_original: Vec<u8>,
    edit_instruction: Entity<InputState>,
    edit_bytes: Entity<InputState>,
    edit_status: Option<(String, bool)>,
    edit_serial: u64,
    cpu: Option<String>,
    top: Option<u64>,
    lines: Vec<pb::Instruction>,
    rows: usize,
    follow: bool,
    selected: Option<u64>,
    history: Vec<u64>,
    problem: Option<String>,
    loads: u64,
    seen_pauses: u64,
    hints: Hints,
    show_regs: bool,
    show_tools: bool,
    reg_group: Option<String>,
    tab: Tab,
    strip: Option<Strip>,
    strip_key: Option<(String, u64, u64)>,
    modules: Vec<pb::Module>,
    threads: Vec<pb::Thread>,
    frames: Vec<pb::StackFrame>,
    tools_loaded: u64,
    seen_request: u64,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    root_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    logo: Arc<Image>,
    _subscription: Subscription,
    _search_subscription: Subscription,
    _edit_subscriptions: [Subscription; 2],
}

fn stored(key: &str, fallback: &str) -> String {
    storage::get_string(&format!("disasm.{key}")).unwrap_or_else(|| fallback.to_owned())
}

impl Disassembly {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let panel_input = cx.new(|cx| InputState::new(window, cx));
        let subscription = cx.subscribe_in(
            &panel_input,
            window,
            |this, state, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let text = state.read(cx).value().to_string();
                    this.submit_panel(&text, window, cx);
                }
            },
        );
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(Mode::from_key(&stored("searchMode", "text")).placeholder())
        });
        let search_subscription = cx.subscribe_in(
            &search_input,
            window,
            |this, _, event: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { shift, .. } = event {
                    this.step_match(if *shift { -1 } else { 1 }, cx);
                }
            },
        );
        let edit_instruction = cx.new(|cx| InputState::new(window, cx).placeholder("Instruction"));
        let edit_bytes = cx.new(|cx| InputState::new(window, cx).placeholder("Bytes (hex)"));
        let edit_subscriptions = [
            cx.subscribe_in(
                &edit_instruction,
                window,
                |this, state, event: &InputEvent, window, cx| match event {
                    InputEvent::Change if state.focus_handle(cx).is_focused(window) => {
                        this.edit_changed(false, window, cx)
                    }
                    InputEvent::PressEnter { .. } => this.write_edit(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &edit_bytes,
                window,
                |this, state, event: &InputEvent, window, cx| match event {
                    InputEvent::Change if state.focus_handle(cx).is_focused(window) => {
                        this.edit_changed(true, window, cx)
                    }
                    InputEvent::PressEnter { .. } => this.write_edit(window, cx),
                    _ => {}
                },
            ),
        ];
        let hints = match stored("hints", "full").as_str() {
            "addresses" => Hints::Addresses,
            "off" => Hints::Off,
            _ => Hints::Full,
        };
        let tab = match stored("tab", "breakpoints").as_str() {
            "callstack" => Tab::CallStack,
            "threads" => Tab::Threads,
            "watches" => Tab::Watches,
            "modules" => Tab::Modules,
            _ => Tab::Breakpoints,
        };
        Self {
            focus: cx.focus_handle(),
            panel_input,
            panel: None,
            search_open: false,
            search_mode: Mode::from_key(&stored("searchMode", "text")),
            search_input,
            search: None,
            search_state: None,
            search_key: String::new(),
            search_scope: String::new(),
            search_at: None,
            edit_at: None,
            edit_original: Vec::new(),
            edit_instruction,
            edit_bytes,
            edit_status: None,
            edit_serial: 0,
            cpu: None,
            top: None,
            lines: Vec::new(),
            rows: 30,
            follow: true,
            selected: None,
            history: Vec::new(),
            problem: None,
            loads: 0,
            seen_pauses: u64::MAX,
            hints,
            show_regs: stored("regs", "on") == "on",
            show_tools: stored("tools", "on") == "on",
            reg_group: None,
            tab,
            strip: None,
            strip_key: None,
            modules: Vec::new(),
            threads: Vec::new(),
            frames: Vec::new(),
            tools_loaded: u64::MAX,
            seen_request: 0,
            bounds: Rc::new(Cell::new(None)),
            root_bounds: Rc::new(Cell::new(None)),
            logo: Arc::new(Image::from_bytes(
                ImageFormat::Webp,
                include_bytes!("../../../assets/codedesigner-logo.webp").to_vec(),
            )),
            _subscription: subscription,
            _search_subscription: search_subscription,
            _edit_subscriptions: edit_subscriptions,
        }
    }

    fn cpu(&self, cx: &App) -> Option<pb::Cpu> {
        let d = target::description(cx)?;
        let usable = |c: &&pb::Cpu| {
            c.capabilities.is_empty() || c.capabilities.iter().any(|x| x == "code.disassemble")
        };
        self.cpu
            .as_ref()
            .and_then(|id| d.cpus.iter().find(|c| &c.id == id))
            .or_else(|| d.cpus.iter().find(usable))
            .cloned()
    }

    fn pc(&self, cx: &App) -> Option<u64> {
        let cpu = self.cpu(cx)?;
        target::console(cx)?
            .paused
            .as_ref()?
            .pcs
            .get(&cpu.id)
            .copied()
    }

    fn digits(cpu: &pb::Cpu) -> usize {
        (cpu.address_bits as usize).div_ceil(4).max(4)
    }

    fn load(&mut self, address: u64, before: u32, cx: &mut Context<Self>) {
        let Some(cpu) = self.cpu(cx) else { return };
        self.loads += 1;
        let mine = self.loads;
        let weak = cx.entity().downgrade();
        let hints = if has_capability(cx, "code.hints", Some(&cpu.id)) {
            self.hints.wire()
        } else {
            pb::HintLevel::None
        };
        let request = pb::DisassembleRequest {
            cpu: cpu.id.clone(),
            address: Some(pb::Address {
                space: cpu.code_space.clone(),
                address,
            }),
            count: self.rows as u32 + 2,
            before,
            hints: hints as i32,
            ..Default::default()
        };
        // A memory dump's lines are answered by memory_dump.rs; the rest by the emulator.
        let Some(task) = super::memory_dump::disassemble(cx, request) else {
            return;
        };
        cx.spawn(async move |_, cx| {
            let reply = match task.await {
                Ok(Ok(reply)) => reply.into_inner(),
                Ok(Err(status)) => {
                    let _ = weak.update(cx, |this, cx| {
                        if mine == this.loads {
                            this.problem = Some(super::cdp::describe(&status));
                            cx.notify();
                        }
                    });
                    return;
                }
                Err(e) => {
                    let _ = weak.update(cx, |this, cx| {
                        if mine == this.loads {
                            this.problem = Some(e);
                            cx.notify();
                        }
                    });
                    return;
                }
            };
            {
                let _ = weak.update(cx, |this, cx| {
                    if mine != this.loads {
                        return;
                    }
                    let at = reply
                        .instructions
                        .iter()
                        .position(|i| i.address >= address)
                        .unwrap_or(0);
                    let start = at.saturating_sub(before as usize);
                    this.lines = reply.instructions[start..].to_vec();
                    this.top = Some(this.lines.first().map(|i| i.address).unwrap_or(address));
                    this.problem = this
                        .lines
                        .is_empty()
                        .then(|| "Nothing can be read here.".to_owned());
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn go_to(&mut self, address: u64, cx: &mut Context<Self>) {
        if let Some(top) = self.top {
            self.history.push(top);
        }
        self.follow = false;
        self.selected = Some(address);
        self.load(address, (self.rows / 3) as u32, cx);
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(address) = self.history.pop() {
            self.follow = false;
            self.load(address, 0, cx);
        }
    }

    fn follow_pc(&mut self, cx: &mut Context<Self>) {
        self.follow = true;
        if let Some(pc) = self.pc(cx) {
            self.selected = Some(pc);
            self.load(pc, (self.rows / 3) as u32, cx);
        }
        cx.notify();
    }

    fn scroll(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(top) = self.top else { return };
        if delta > 0 {
            let ix = (delta as usize).min(self.lines.len().saturating_sub(1));
            if let Some(line) = self.lines.get(ix) {
                self.load(line.address, 0, cx);
            }
        } else if delta < 0 {
            self.load(top, delta.unsigned_abs() as u32, cx);
        }
    }

    fn toggle(&mut self, key: &str, cx: &mut Context<Self>) {
        let on = match key {
            "regs" => {
                self.show_regs = !self.show_regs;
                self.show_regs
            }
            _ => {
                self.show_tools = !self.show_tools;
                self.show_tools
            }
        };
        storage::set(&format!("disasm.{key}"), if on { "on" } else { "off" });
        cx.notify();
    }

    fn open_panel(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        if self.panel == Some(panel) {
            self.panel = None;
            cx.notify();
            return;
        }
        self.panel = Some(panel);
        let text = match (panel, self.selected, self.cpu(cx)) {
            (Panel::SetPc, Some(s), Some(cpu)) => {
                format!("{s:0width$x}", width = Self::digits(&cpu))
            }
            _ => String::new(),
        };
        let placeholder = if panel == Panel::SetPc {
            "New PC address (hex)"
        } else {
            "Go to address (hex)"
        };
        self.panel_input.update(cx, |s, cx| {
            s.set_placeholder(placeholder, window, cx);
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn submit_panel(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(address) = parse_address(text) else {
            self.problem = Some(format!("'{}' is not a hex address.", text.trim()));
            cx.notify();
            return;
        };
        match self.panel {
            Some(Panel::SetPc) => self.set_pc(address, cx),
            _ => self.go_to(address, cx),
        }
        self.panel = None;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.search.take() {
            r.cancel();
        }
        self.search_key.clear();
        self.search_state = None;
        self.search_at = None;
        self.search_open = false;
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn set_search_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        self.search_mode = mode;
        storage::set("disasm.searchMode", mode.key());
        self.search_input.update(cx, |s, cx| {
            s.set_placeholder(mode.placeholder(), window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn search_query(&self, cx: &App) -> String {
        self.search_input.read(cx).value().to_string()
    }

    /// What the results are for, so Enter steps through them until the search changes.
    fn current_search_key(&self, cx: &App) -> String {
        format!(
            "{}|{}|{}",
            self.cpu(cx).map(|c| c.id).unwrap_or_default(),
            self.search_mode.key(),
            self.search_query(cx)
        )
    }

    /// Selects a match and shows it a few rows down.
    fn show_match(&mut self, address: u64, cx: &mut Context<Self>) {
        self.search_at = Some(address);
        self.follow = false;
        self.selected = Some(address);
        self.load(address, 3, cx);
    }

    fn start_search(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.search.take() {
            r.cancel();
        }
        self.search_key = self.current_search_key(cx);
        self.search_at = None;
        let (Some(cpu), Some(d), Some(cdp)) = (
            self.cpu(cx),
            target::description(cx).cloned(),
            target::connection(cx),
        ) else {
            return;
        };
        let focus = self.selected.or(self.pc(cx)).or(self.top).unwrap_or(0);
        let Some((start, length, name)) = search::search_range(&d, &cpu.code_space, focus) else {
            self.search_state = Some(search::State {
                progress: 1.,
                done: true,
                error: Some("Nothing here can be searched: go to code or RAM first.".into()),
                ..Default::default()
            });
            cx.notify();
            return;
        };
        self.search_scope = name;
        let labels: Vec<search::NamedLabel> = labels::labels(cx)
            .map(|l| {
                l.in_space(&cpu.code_space)
                    .map(|r| search::NamedLabel {
                        address: r.label.address,
                        name: r.label.name.clone(),
                        size: r.label.size,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let instruction_size = self
            .lines
            .first()
            .map(|l| l.bytes.len() as u64)
            .filter(|&n| n > 0 && !variable_length(&cpu.isa))
            .unwrap_or(4);
        let running = search::start(
            cdp,
            search::Request {
                cpu: cpu.id.clone(),
                isa: cpu.isa.clone(),
                big_endian: cpu.big_endian,
                space: cpu.code_space.clone(),
                start,
                length,
                mode: self.search_mode,
                query: self.search_query(cx),
                instruction_size,
                labels,
                server_search: has_capability(cx, "code.search", Some(&cpu.id)),
            },
        );
        self.search_state = Some(running.snapshot());
        self.search = Some(running.clone());
        // The first match from where the listing is, once one is known (wrapping to the first when none is below).
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let mut shown = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let state = running.snapshot();
                let alive = weak.update(cx, |this, cx| {
                    let mine = this
                        .search
                        .as_ref()
                        .is_some_and(|r| Arc::ptr_eq(&r.state, &running.state));
                    if !mine {
                        return false;
                    }
                    if !shown && !state.matches.is_empty() {
                        let after = state.matches.iter().copied().find(|&m| m >= focus);
                        if after.is_some() || state.done {
                            shown = true;
                            this.show_match(after.unwrap_or(state.matches[0]), cx);
                        }
                    }
                    this.search_state = Some(state.clone());
                    cx.notify();
                    true
                });
                if !matches!(alive, Ok(true)) || state.done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// The next (1) or previous (-1) match, starting the search when it changed.
    fn step_match(&mut self, direction: i32, cx: &mut Context<Self>) {
        if self.search_key != self.current_search_key(cx) || self.search_state.is_none() {
            self.start_search(cx);
            return;
        }
        let Some(matches) = self.search_state.as_ref().map(|s| s.matches.clone()) else {
            return;
        };
        if matches.is_empty() {
            return;
        }
        let n = matches.len() as i64;
        let index = self
            .search_at
            .and_then(|a| matches.iter().position(|&m| m == a));
        let next = match index {
            Some(i) => (i as i64 + direction as i64).rem_euclid(n) as usize,
            None if direction > 0 => {
                let from = self.selected.unwrap_or(0);
                matches.iter().position(|&m| m > from).unwrap_or(0)
            }
            None => matches.len() - 1,
        };
        self.show_match(matches[next], cx);
    }

    /// Lists what refers to an address: a references search from the right-click menu.
    fn find_references(&mut self, address: u64, window: &mut Window, cx: &mut Context<Self>) {
        let digits = self.cpu(cx).map(|c| Self::digits(&c)).unwrap_or(8);
        self.search_open = true;
        self.set_search_mode(Mode::Refs, window, cx);
        self.search_input.update(cx, |s, cx| {
            s.set_value(format!("0x{address:0digits$X}"), window, cx)
        });
        self.start_search(cx);
    }

    /// "3 of 12 in EE RAM", or where the search is.
    fn search_status(&self) -> (String, bool) {
        let Some(s) = &self.search_state else {
            return (String::new(), false);
        };
        if let Some(e) = &s.error {
            return (e.clone(), true);
        }
        let n = format!("{}{}", s.matches.len(), if s.truncated { "+" } else { "" });
        let scope = &self.search_scope;
        if !s.done {
            let found = if s.matches.is_empty() {
                String::new()
            } else {
                format!(" · {n} found")
            };
            return (
                format!(
                    "Searching {scope}… {}%{found}",
                    (s.progress * 100.).round() as u32
                ),
                false,
            );
        }
        if s.matches.is_empty() {
            return (format!("No results in {scope}"), false);
        }
        let index = self
            .search_at
            .and_then(|a| s.matches.iter().position(|&m| m == a))
            .map(|i| (i + 1).to_string())
            .unwrap_or_else(|| "–".into());
        (format!("{index} of {n} in {scope}"), false)
    }

    /// Opens the instruction editor on a line of the listing.
    fn open_edit(&mut self, address: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(cpu) = self.cpu(cx) else { return };
        let Some(line) = self.lines.iter().find(|l| l.address == address).cloned() else {
            return;
        };
        self.edit_at = Some(address);
        self.edit_original = line.bytes.clone();
        self.edit_serial += 1;
        self.edit_status = (!has_capability(cx, "code.assemble", Some(&cpu.id))).then(|| {
            (
                "This emulator cannot assemble: type the bytes instead.".to_owned(),
                false,
            )
        });
        let text = format!("{} {}", line.mnemonic, line.operands)
            .trim()
            .to_owned();
        let bytes = edit_bytes_text(&line.bytes, cpu.big_endian, &cpu.isa);
        self.edit_bytes
            .update(cx, |s, cx| s.set_value(bytes, window, cx));
        self.edit_instruction.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn close_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_at = None;
        self.edit_serial += 1;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// One field changed: after a short pause, assemble the instruction into bytes, or disassemble the bytes.
    fn edit_changed(&mut self, from_bytes: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.edit_serial += 1;
        let serial = self.edit_serial;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.edit_serial == serial {
                    this.translate_edit(from_bytes, serial, window, cx);
                }
            });
        })
        .detach();
    }

    fn translate_edit(
        &mut self,
        from_bytes: bool,
        serial: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(cpu), Some(address)) = (self.cpu(cx), self.edit_at) else {
            return;
        };
        if from_bytes {
            let text = self.edit_bytes.read(cx).value().to_string();
            let Some(bytes) = parse_edit_bytes(&text, cpu.big_endian, &cpu.isa) else {
                self.edit_status = Some((
                    "The bytes are hex: a word like 24020005, or bytes like 05 00 02 24.".into(),
                    true,
                ));
                cx.notify();
                return;
            };
            let request = pb::DisassembleRequest {
                cpu: cpu.id.clone(),
                address: Some(pb::Address {
                    space: cpu.code_space.clone(),
                    address,
                }),
                count: 1,
                data: bytes,
                ..Default::default()
            };
            let Some(task) = super::memory_dump::disassemble(cx, request) else {
                return;
            };
            cx.spawn_in(window, async move |this, cx| {
                let result = task.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.edit_serial != serial {
                        return;
                    }
                    match result {
                        Ok(Ok(reply)) => {
                            let text = reply
                                .into_inner()
                                .instructions
                                .first()
                                .map(|i| format!("{} {}", i.mnemonic, i.operands).trim().to_owned())
                                .unwrap_or_default();
                            this.edit_status = None;
                            this.edit_instruction
                                .update(cx, |s, cx| s.set_value(text, window, cx));
                        }
                        Ok(Err(status)) => {
                            this.edit_status = Some((super::cdp::describe(&status), true))
                        }
                        Err(e) => this.edit_status = Some((e.to_string(), true)),
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if !has_capability(cx, "code.assemble", Some(&cpu.id)) {
            return;
        }
        let source = self.edit_instruction.read(cx).value().to_string();
        let request = pb::AssembleRequest {
            isa: cpu.isa.clone(),
            address,
            source,
            ..Default::default()
        };
        let (big_endian, isa) = (cpu.big_endian, cpu.isa.clone());
        let Some(task) = super::memory_dump::assemble(cx, &cpu.id, request) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.edit_serial != serial {
                    return;
                }
                match result {
                    Ok(Ok(reply)) => {
                        let reply = reply.into_inner();
                        if reply.errors.is_empty() {
                            this.edit_status = None;
                            let text = edit_bytes_text(&reply.data, big_endian, &isa);
                            this.edit_bytes
                                .update(cx, |s, cx| s.set_value(text, window, cx));
                        } else {
                            let message = reply
                                .errors
                                .iter()
                                .map(|e| {
                                    if e.column > 0 {
                                        format!("column {}: {}", e.column, e.message)
                                    } else {
                                        e.message.clone()
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join("; ");
                            this.edit_status = Some((message, true));
                        }
                    }
                    Ok(Err(status)) => {
                        this.edit_status = Some((super::cdp::describe(&status), true))
                    }
                    Err(e) => this.edit_status = Some((e.to_string(), true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Writes the bytes to memory, and shows the line again.
    fn write_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(cpu), Some(address)) = (self.cpu(cx), self.edit_at) else {
            return;
        };
        let text = self.edit_bytes.read(cx).value().to_string();
        let Some(bytes) = parse_edit_bytes(&text, cpu.big_endian, &cpu.isa) else {
            self.edit_status = Some(("The bytes are not hex.".into(), true));
            cx.notify();
            return;
        };
        self.close_edit(window, cx);
        if bytes == self.edit_original {
            return;
        }
        let request = pb::WriteMemoryRequest {
            address: Some(pb::Address {
                space: cpu.code_space.clone(),
                address,
            }),
            data: bytes,
        };
        let weak = cx.entity().downgrade();
        super::memory_dump::write_memory(cx, request, move |cx| {
            let _ = weak.update(cx, |this, cx| {
                this.strip_key = None;
                if let Some(top) = this.top {
                    this.load(top, 0, cx);
                }
                cx.notify();
            });
        });
    }

    fn set_pc(&mut self, address: u64, cx: &mut Context<Self>) {
        let Some(cpu) = self.cpu(cx) else { return };
        let Some(reg) = cpu
            .register_groups
            .iter()
            .flat_map(|g| &g.registers)
            .find(|r| r.kind == pb::RegisterKind::ProgramCounter as i32)
        else {
            self.problem = Some("This CPU names no program counter.".into());
            cx.notify();
            return;
        };
        let bytes = address.to_le_bytes()[..(reg.bits as usize).div_ceil(8).min(8)].to_vec();
        target::write_register(cpu.id, reg.id.clone(), bytes, cx);
        self.selected = Some(address);
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let selected_ix = self
            .selected
            .and_then(|a| self.lines.iter().position(|l| l.address == a));
        let plain = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.shift;
        match ks.key.as_str() {
            "down" if plain => match selected_ix {
                Some(ix) if ix + 1 < self.rows.min(self.lines.len()) => {
                    self.selected = Some(self.lines[ix + 1].address)
                }
                Some(_) => self.scroll(1, cx),
                None => self.selected = self.lines.first().map(|l| l.address),
            },
            "up" if plain => match selected_ix {
                Some(ix) if ix > 0 => self.selected = Some(self.lines[ix - 1].address),
                Some(_) => self.scroll(-1, cx),
                None => self.selected = self.lines.first().map(|l| l.address),
            },
            "pagedown" => self.scroll(self.rows as isize - 2, cx),
            "pageup" => self.scroll(-(self.rows as isize - 2), cx),
            "f9" => {
                if let (Some(cpu), Some(address)) = (self.cpu(cx), self.selected) {
                    target::toggle_breakpoint(cpu.id, address, cx);
                }
            }
            "f10" if ks.modifiers.control => {
                if let (Some(cpu), Some(address)) = (self.cpu(cx), self.selected) {
                    target::run_to(cpu.id, address, cx);
                }
            }
            "enter" => {
                if let Some(target) = selected_ix.and_then(|ix| self.lines[ix].target) {
                    self.go_to(target, cx);
                }
            }
            "backspace" if plain => self.back(cx),
            "n" if plain && self.selected.is_some() => {
                if let Some(address) = self.selected {
                    window.defer(cx, move |window, cx| edit_label(address, window, cx));
                }
            }
            "left" if ks.modifiers.alt => self.back(cx),
            "g" if ks.modifiers.control => self.open_panel(Panel::GoTo, window, cx),
            "f" if ks.modifiers.control => self.open_search(window, cx),
            "f3" => self.step_match(if ks.modifiers.shift { -1 } else { 1 }, cx),
            "escape" if self.panel.is_some() => self.panel = None,
            "escape" if self.search_open => self.close_search(window, cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = f32::from(event.delta.pixel_delta(px(ROW)).y);
        // Three lines a wheel notch, as the web build's.
        let lines = if delta < 0. {
            3
        } else if delta > 0. {
            -3
        } else {
            0
        };
        if lines != 0 {
            self.follow = false;
            self.scroll(lines, cx);
        }
    }

    /// Reads the three hex strip rows around `focus` when they change (and on each pause).
    fn load_strip(&mut self, space: &str, focus: u64, pauses: u64, cx: &mut Context<Self>) {
        let start = (focus / STRIP * STRIP).saturating_sub(STRIP);
        let key = (space.to_owned(), start, pauses);
        if self.strip_key.as_ref() == Some(&key) {
            return;
        }
        self.strip_key = Some(key);
        let weak = cx.entity().downgrade();
        let request = pb::ReadMemoryRequest {
            range: Some(pb::AddressRange {
                space: space.to_owned(),
                address: start,
                length: STRIP * STRIP_ROWS,
            }),
            peek: true,
        };
        super::memory_dump::read_memory(cx, request, move |reply, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.strip = Some(Strip {
                    start,
                    bytes: reply.data,
                });
                cx.notify();
            });
        });
    }

    /// Loads what the debug tools tab shows (modules, threads, the call stack), once per pause.
    fn load_tools(&mut self, cpu: &pb::Cpu, pauses: u64, cx: &mut Context<Self>) {
        if self.tools_loaded == pauses {
            return;
        }
        self.tools_loaded = pauses;
        let weak = cx.entity().downgrade();
        let cpu_id = cpu.id.clone();
        match self.tab {
            Tab::Modules if has_capability(cx, "modules", None) => target::call(
                cx,
                "Modules.List",
                |c| async move {
                    c.modules_client()
                        .list(pb::ListModulesRequest { cpu: String::new() })
                        .await
                },
                move |r, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.modules = r.modules;
                        cx.notify();
                    });
                },
            ),
            Tab::Threads if has_capability(cx, "threads", Some(&cpu_id)) => target::call(
                cx,
                "Threads.List",
                |c| async move {
                    c.threads_client()
                        .list(pb::ListThreadsRequest { cpu: cpu_id })
                        .await
                },
                move |r, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.threads = r.threads;
                        cx.notify();
                    });
                },
            ),
            Tab::CallStack if has_capability(cx, "call-stack", Some(&cpu_id)) => target::call(
                cx,
                "Threads.CallStack",
                |c| async move {
                    c.threads_client()
                        .call_stack(pb::CallStackRequest {
                            cpu: cpu_id,
                            thread: String::new(),
                        })
                        .await
                },
                move |r, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.frames = r.frames;
                        cx.notify();
                    });
                },
            ),
            _ => {}
        }
    }
}

impl Focusable for Disassembly {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// What labels say about one row of the listing.
struct RowLabels {
    name: Option<String>,
    tip: Option<String>,
    target_name: Option<String>,
    comment: String,
    tokens: Vec<(String, Rgba)>,
    /// Operand numbers that are I/O register addresses, and their names.
    operand_names: HashMap<String, String>,
}

/// Names an address (your label, in the set labels go in), or removes your name for it (Add / Rename Label, N).
fn edit_label(address: u64, window: &mut Window, cx: &mut App) {
    // Kept where the label index keys it (an address's mirrors share its label).
    let address = target::description(cx)
        .map(|d| label_address(d, label_sets::EE_SPACE, address))
        .unwrap_or(address);
    let own = label_sets::user_label_at(cx, label_sets::EE_SPACE, address);
    let shown = labels::labels(cx)
        .and_then(|l| l.at(label_sets::EE_SPACE, address))
        .map(|l| l.label.name.clone());
    let title = format!(
        "{} at 0x{address:08X}{}",
        if own.is_some() {
            "Rename your label"
        } else {
            "Add a label"
        },
        match (&own, shown) {
            (None, Some(name)) => format!(" (shown now: {name})"),
            _ => String::new(),
        }
    );
    let placeholder = if own.is_some() {
        format!("{title}: new name, or empty to remove your label")
    } else {
        format!("{title}: name")
    };
    crate::workbench::quick_input::prompt_with(
        placeholder,
        own.map(|e| e.name).unwrap_or_default(),
        move |name, _, cx| {
            if let Err(e) = label_sets::set_user_label(cx, label_sets::EE_SPACE, address, &name) {
                crate::platform::output::log(cx, e);
            }
        },
        window,
        cx,
    );
}

// ── Pieces ──────────────────────────────────────────────────────────────────

/// A Code Designer tool button (`.cd-tool`).
pub(super) fn tool(
    id: impl Into<ElementId>,
    glyph: Option<Glyph>,
    label: impl Into<SharedString>,
    active: bool,
    enabled: bool,
) -> Stateful<Div> {
    let fg = if active { c(0xffffff) } else { c(0xd4d4d4) };
    div()
        .id(id.into())
        .h(px(22.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(5.))
        .rounded(px(3.))
        .border_1()
        .border_color(if active { c(0x1177bb) } else { panel_border() })
        .bg(if active {
            c(0x0e639c)
        } else {
            rgba(0xffffff14)
        })
        .text_color(fg)
        .font_family(theme::MONO_FONT)
        .text_size(px(11.5))
        .when(!enabled, |d| d.opacity(0.45))
        .when(enabled && !active, |d| {
            d.hover(|s| s.bg(rgba(0xffffff24)).text_color(c(0xffffff)))
        })
        .when_some(glyph, |d, g| d.child(icon(g, px(13.)).text_color(fg)))
        .child(label.into())
}

/// A tool that opens a menu (the CPU and Hints selects): gpui-component's button, dressed as `.cd-tool`.
pub(super) fn tool_button(
    id: &'static str,
    label: impl Into<SharedString>,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::Sizable;
    gpui_kit::component::button::Button::new(id)
        .label(label)
        .dropdown_caret(true)
        .xsmall()
        .h(px(22.))
        .px(px(8.))
        .rounded(px(3.))
        .border_1()
        .border_color(panel_border())
        .bg(rgba(0xffffff14))
        .text_color(c(0xd4d4d4))
        .font_family(theme::MONO_FONT)
        .text_size(px(11.5))
}

/// A small tab (`.cd-tab`): register groups, debug tools.
fn cd_tab(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    count: usize,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .px(px(9.))
        .py(px(2.))
        .flex()
        .items_center()
        .rounded(px(3.))
        .border_1()
        .border_color(if active {
            c(0x1177bb)
        } else {
            rgba(0x00000000)
        })
        .bg(if active {
            c(0x0e639c)
        } else {
            rgba(0x00000000)
        })
        .text_color(if active {
            c(0xffffff)
        } else {
            theme::description_foreground()
        })
        .when(active, |d| d.font_weight(gpui_kit::FontWeight::SEMIBOLD))
        .when(!active, |d| {
            d.hover(|s| s.bg(rgba(0xffffff0f)).text_color(theme::foreground()))
        })
        .font_family(theme::MONO_FONT)
        .text_size(px(11.))
        .child(label.into())
        .when(count > 0, |d| {
            d.child(div().ml(px(5.)).opacity(0.75).child(count.to_string()))
        })
}

fn empty_note(text: &'static str) -> AnyElement {
    div()
        .px(px(20.))
        .py(px(10.))
        .text_color(theme::description_foreground())
        .font_family(theme::UI_FONT)
        .text_size(px(13.))
        .child(text)
        .into_any_element()
}

fn th(text: &'static str, right: bool) -> Div {
    div()
        .px(px(10.))
        .py(px(3.))
        .text_size(px(10.5))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .text_color(theme::description_foreground())
        .when(right, |d| d.flex().justify_end())
        .child(text.to_uppercase())
}

impl Render for Disassembly {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A memory dump reads without an emulator.
        let connected = target::console(cx).is_some_and(|c| c.state == State::Connected)
            || super::memory_dump::any(cx);
        let Some(d) = target::description(cx).filter(|_| connected).cloned() else {
            return div()
                .size_full()
                .p(px(20.))
                .text_color(theme::description_foreground())
                .child("No emulator is connected. Start one from Run and Debug.")
                .into_any_element();
        };
        if self.cpu(cx).is_none() {
            return div()
                .size_full()
                .p(px(20.))
                .child("This emulator describes no CPU to disassemble.")
                .into_any_element();
        }
        // A label's Go to: its CPU, at its address.
        if let Some((cpu_id, address, serial)) =
            cx.try_global::<Request>().and_then(|r| r.0.clone())
            && serial != self.seen_request
        {
            self.seen_request = serial;
            if d.cpus.iter().any(|c| c.id == cpu_id) && self.cpu.as_deref() != Some(&cpu_id) {
                self.cpu = Some(cpu_id);
                self.lines.clear();
                self.history.clear();
                self.reg_group = None;
            }
            self.go_to(address, cx);
            self.selected = Some(address);
        }
        let Some(cpu) = self.cpu(cx) else {
            return div().into_any_element();
        };
        label_sets::follow_game(cx);
        let digits = Self::digits(&cpu);
        let paused = target::console(cx).and_then(|c| c.paused.clone());

        // Fit the rows to the height drawn last frame.
        if let Some(b) = self.bounds.get() {
            let rows = ((f32::from(b.size.height) / ROW).floor() as usize).max(1);
            if rows != self.rows {
                self.rows = rows;
                // Following the PC, it stays in view; else the top line stays put.
                let pc = self.follow.then(|| self.pc(cx)).flatten();
                let visible = |at: u64| {
                    self.lines
                        .iter()
                        .take(rows.saturating_sub(2))
                        .any(|l| l.address == at)
                };
                match (pc, self.top) {
                    (Some(pc), _) if !visible(pc) => self.load(pc, (rows / 3) as u32, cx),
                    (_, Some(top)) => self.load(top, 0, cx),
                    _ => {}
                }
            }
        }
        let pauses = target::console(cx).map(|c| c.pauses).unwrap_or(0);
        let pc = self.pc(cx);
        if pauses != self.seen_pauses {
            self.seen_pauses = pauses;
            target::refresh_cpu_registers(cpu.id.clone(), cx);
            if let Some(pc) = pc
                && (self.follow || self.top.is_none())
            {
                self.selected = Some(pc);
                let shown = self
                    .lines
                    .iter()
                    .take(self.rows.saturating_sub(2))
                    .any(|l| l.address == pc);
                if !shown {
                    self.load(pc, (self.rows / 3) as u32, cx);
                }
            }
        }
        if self.top.is_none() && self.loads == 0 {
            let start = pc.unwrap_or_else(|| {
                d.spaces
                    .iter()
                    .find(|s| s.id == cpu.code_space)
                    .map(|s| {
                        if s.base <= 0x10_0000 && s.base + s.size > 0x10_0000 {
                            0x10_0000
                        } else {
                            s.base
                        }
                    })
                    .unwrap_or(0)
            });
            self.load(start, 0, cx);
        }

        // The line in focus (selected, else the PC) and its hex strip.
        let focus = self.selected.or(pc);
        let focus_len = focus
            .and_then(|f| self.lines.iter().find(|l| l.address == f))
            .map(|l| l.bytes.len() as u64)
            .unwrap_or(4);
        if let Some(f) = focus {
            let space = cpu.code_space.clone();
            self.load_strip(&space, f, pauses, cx);
        }
        if self.show_tools {
            self.load_tools(&cpu, pauses, cx);
        }

        let toolbar = self
            .render_toolbar(&d, &cpu, paused.is_some(), cx)
            .into_any_element();
        let panel = self
            .panel
            .map(|p| self.render_panel(p, cx).into_any_element());
        let search_bar = self
            .search_open
            .then(|| self.render_search(cx).into_any_element());
        let edit_bar = self
            .edit_at
            .map(|a| self.render_edit(a, digits, cx).into_any_element());
        let strip = focus
            .zip(self.strip.as_ref())
            .map(|(f, s)| render_strip(s, f, focus_len, digits).into_any_element());
        let listing = self.render_listing(&cpu, digits, pc, cx).into_any_element();
        let regs = self.show_regs.then(|| {
            self.render_registers(&cpu, paused.is_some(), cx)
                .into_any_element()
        });
        let tools = self
            .show_tools
            .then(|| self.render_tools(&cpu, cx).into_any_element());

        // The CodeDesigner dragon, faint behind the listing (`.disasm.cd::before`): centred, 112px down,
        // min(70%, 440px) wide and square.
        let width = self
            .root_bounds
            .get()
            .map(|b| f32::from(b.size.width))
            .unwrap_or(800.);
        let logo_size = (width * 0.7).min(440.).min(width - 64.).max(0.);
        let root_bounds = self.root_bounds.clone();
        // The register dock hides below 760px, as the web build's container query does.
        let wide = width > 760.;

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(theme::editor_bg())
            .font_family(theme::MONO_FONT)
            .text_size(px(FONT))
            .child(
                canvas(move |b, _, _| root_bounds.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .top(px(112.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(img(self.logo.clone()).size(px(logo_size)).opacity(0.04)),
            )
            .child(toolbar)
            .children(panel)
            .children(search_bar)
            .children(edit_bar)
            .children(strip)
            .when_some(self.problem.clone(), |d, p| {
                d.child(
                    div()
                        .px(px(12.))
                        .py(px(4.))
                        .text_color(c(0xf48771))
                        .font_family(theme::UI_FONT)
                        .text_size(px(12.))
                        .child(p),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(listing)
                    .when(wide, |d| d.children(regs)),
            )
            .children(tools)
            .into_any_element()
    }
}

impl Disassembly {
    fn render_toolbar(
        &mut self,
        d: &pb::TargetDescription,
        cpu: &pb::Cpu,
        paused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let weak = cx.entity().downgrade();
        let cpus: Vec<(String, String)> = d
            .cpus
            .iter()
            .filter(|c| {
                c.capabilities.is_empty() || c.capabilities.iter().any(|x| x == "code.disassemble")
            })
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        let can_set_pc = paused
            && cpu
                .register_groups
                .iter()
                .flat_map(|g| &g.registers)
                .any(|r| r.kind == pb::RegisterKind::ProgramCounter as i32 && r.writable);
        let hinting = has_capability(cx, "code.hints", Some(&cpu.id));
        let hints = self.hints;
        let weak_hints = weak.clone();
        let state = if super::memory_dump::get(cx, &cpu.id).is_some() {
            cpu.name.to_uppercase()
        } else {
            format!(
                "{} · {}",
                cpu.name,
                if paused { "paused" } else { "running" }
            )
            .to_uppercase()
        };
        let cpu_name = cpu.name.clone();
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(3.))
            .bg(toolbar_bg())
            .border_b_1()
            .border_color(panel_border())
            .when(cpus.len() > 1, |d| {
                d.child(tool_button("disasm-cpu", cpu_name.clone()).dropdown_menu(
                    move |mut menu, _, _| {
                        for (id, name) in &cpus {
                            let weak = weak.clone();
                            let id = id.clone();
                            menu = menu.item(PopupMenuItem::new(name.clone()).on_click(
                                move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.cpu = Some(id.clone());
                                        this.top = None;
                                        this.loads = 0;
                                        this.lines.clear();
                                        this.history.clear();
                                        this.follow = true;
                                        this.reg_group = None;
                                        cx.notify();
                                    });
                                },
                            ));
                        }
                        menu
                    },
                ))
            })
            .child(
                tool(
                    "disasm-regs",
                    Some(icons::SYMBOL_VARIABLE),
                    "Regs",
                    self.show_regs,
                    true,
                )
                .tooltip(|w, cx| Tooltip::new("Show or hide the registers").build(w, cx))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle("regs", cx))),
            )
            .child(
                tool(
                    "disasm-tools",
                    Some(icons::TOOLS),
                    "Debug Tools",
                    self.show_tools,
                    true,
                )
                .tooltip(|w, cx| Tooltip::new("Show or hide breakpoints and modules").build(w, cx))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle("tools", cx))),
            )
            .child(
                tool(
                    "disasm-goto",
                    Some(icons::ARROW_RIGHT),
                    "Go To",
                    self.panel == Some(Panel::GoTo),
                    true,
                )
                .tooltip(|w, cx| Tooltip::new("Go to an address (Ctrl+G)").build(w, cx))
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_panel(Panel::GoTo, window, cx)
                })),
            )
            .child(
                tool("disasm-labels", Some(icons::TAG), "Labels", false, true)
                    .tooltip(|w, cx| {
                        Tooltip::new("Label Manager: your label sets, structures and live values")
                            .build(w, cx)
                    })
                    .on_click(|_, window, cx| super::label_manager::show(None, window, cx)),
            )
            .child(
                tool(
                    "disasm-search",
                    Some(icons::SEARCH),
                    "Search",
                    self.search_open,
                    true,
                )
                .tooltip(|w, cx| {
                    Tooltip::new("Search the listing and memory (Ctrl+F)").build(w, cx)
                })
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    if this.search_open {
                        this.close_search(window, cx)
                    } else {
                        this.open_search(window, cx)
                    }
                })),
            )
            .when(paused, |d| {
                d.child(
                    tool(
                        "disasm-setpc",
                        Some(icons::DEBUG_START),
                        "Set PC",
                        self.panel == Some(Panel::SetPc),
                        can_set_pc,
                    )
                    .tooltip(|w, cx| Tooltip::new("Move the program counter").build(w, cx))
                    .when(can_set_pc, |d| {
                        d.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.open_panel(Panel::SetPc, window, cx)
                        }))
                    }),
                )
            })
            .child(
                tool(
                    "disasm-back",
                    Some(icons::ARROW_LEFT),
                    "Back",
                    false,
                    !self.history.is_empty(),
                )
                .tooltip(|w, cx| Tooltip::new("Back (Alt+Left)").build(w, cx))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx))),
            )
            .child(
                tool(
                    "disasm-pc",
                    Some(icons::DEBUG_STACKFRAME_FOCUSED),
                    "PC",
                    self.follow,
                    true,
                )
                .tooltip(|w, cx| Tooltip::new("Follow the program counter").build(w, cx))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.follow_pc(cx))),
            )
            .when(hinting, |d| {
                d.child(
                    tool_button("disasm-hints", hints.label())
                        .tooltip(
                            "Comment hints: everything, only addresses, calls and loads, or none",
                        )
                        .dropdown_menu(move |mut menu, _, _| {
                            for level in [Hints::Full, Hints::Addresses, Hints::Off] {
                                let weak = weak_hints.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(level.label())
                                        .checked(level == hints)
                                        .on_click(move |_, _, cx| {
                                            storage::set("disasm.hints", level.key());
                                            let _ = weak.update(cx, |this, cx| {
                                                this.hints = level;
                                                if let Some(top) = this.top {
                                                    this.load(top, 0, cx);
                                                }
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                )
            })
            // Pushed right, on whichever row it wraps to (`.spacer` then `.cd-state`).
            .child(
                div()
                    .ml_auto()
                    .font_family(theme::UI_FONT)
                    .text_size(px(11.))
                    .text_color(if paused { c(0xf0c040) } else { c(0x89d185) })
                    .child(state),
            )
    }

    fn render_panel(&mut self, panel: Panel, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let input = self.panel_input.clone();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .py(px(4.))
            .bg(widget_bg())
            .border_b_1()
            .border_color(panel_border())
            .child(div().w(px(220.)).child(Input::new(&self.panel_input)))
            .child(
                tool(
                    "disasm-panel-go",
                    None,
                    if panel == Panel::SetPc {
                        "Set PC"
                    } else {
                        "Go"
                    },
                    false,
                    true,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let text = input.read(cx).value().to_string();
                    this.submit_panel(&text, window, cx);
                })),
            )
            .child(
                crate::workbench::parts::action_button("disasm-panel-close", icons::CLOSE)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.panel = None;
                        cx.notify();
                    })),
            )
    }

    fn render_edit(
        &mut self,
        address: u64,
        digits: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (status, error) = self.edit_status.clone().unwrap_or_default();
        div()
            .id("disasm-edit-bar")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .py(px(4.))
            .bg(widget_bg())
            .border_b_1()
            .border_color(panel_border())
            .font_family(theme::UI_FONT)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close_edit(window, cx);
                }
            }))
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_color(c(0x4fc1ff))
                    .child(format!("{address:0digits$X}")),
            )
            .child(div().w(px(260.)).child(Input::new(&self.edit_instruction)))
            .child(
                div()
                    .w(px(180.))
                    .font_family(theme::MONO_FONT)
                    .child(Input::new(&self.edit_bytes)),
            )
            .child(
                tool("disasm-edit-write", None, "Write", false, true)
                    .tooltip(|w, cx| Tooltip::new("Write the bytes to memory (Enter)").build(w, cx))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.write_edit(window, cx)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .text_color(if error {
                        c(0xf48771)
                    } else {
                        theme::description_foreground()
                    })
                    .child(status),
            )
            .child(
                crate::workbench::parts::action_button("disasm-edit-close", icons::CLOSE)
                    .tooltip(|w, cx| Tooltip::new("Close (Escape)").build(w, cx))
                    .on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| this.close_edit(window, cx)),
                    ),
            )
    }

    fn render_search(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (status, error) = self.search_status();
        let has_query = !self.search_query(cx).is_empty();
        let has_matches = self
            .search_state
            .as_ref()
            .is_some_and(|s| !s.matches.is_empty());
        let mode = self.search_mode;
        div()
            .id("disasm-search-bar")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .mx(px(8.))
            .mt(px(6.))
            .mb(px(2.))
            .px(px(10.))
            .py(px(6.))
            .border_1()
            .border_color(panel_border())
            .rounded(px(8.))
            .bg(widget_bg())
            .font_family(theme::UI_FONT)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    this.close_search(window, cx);
                }
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(120.))
                    .max_w(px(400.))
                    .when(error, |d| {
                        d.border_1().border_color(c(0xf48771)).rounded(px(6.))
                    })
                    .child(Input::new(&self.search_input).cleanable(true)),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .children(Mode::ALL.into_iter().map(|m| {
                        let active = m == mode;
                        div()
                            .id(SharedString::from(format!("disasm-search-{}", m.key())))
                            .h(px(22.))
                            .min_w(px(28.))
                            .px(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .border_1()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(11.5))
                            .cursor_pointer()
                            .when(active, |d| {
                                d.bg(c(0x0e639c))
                                    .border_color(c(0x1177bb))
                                    .text_color(c(0xffffff))
                            })
                            .when(!active, |d| {
                                d.bg(rgba(0xffffff1a))
                                    .border_color(panel_border())
                                    .text_color(c(0xcccccc))
                                    .hover(|s| s.bg(rgba(0xffffff33)))
                            })
                            .tooltip(move |w, cx| Tooltip::new(m.title()).build(w, cx))
                            .child(m.label())
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.set_search_mode(m, window, cx)
                            }))
                    })),
            )
            .child(
                tool(
                    "disasm-search-prev",
                    Some(icons::CHEVRON_UP),
                    "",
                    false,
                    has_matches,
                )
                .tooltip(|w, cx| Tooltip::new("Previous match (Shift+Enter)").build(w, cx))
                .when(has_matches, |d| {
                    d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.step_match(-1, cx)))
                }),
            )
            .child(
                tool(
                    "disasm-search-next",
                    Some(icons::CHEVRON_DOWN),
                    "",
                    false,
                    has_query,
                )
                .tooltip(|w, cx| Tooltip::new("Next match (Enter)").build(w, cx))
                .when(has_query, |d| {
                    d.on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.step_match(1, cx)))
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .text_color(if error {
                        c(0xf48771)
                    } else {
                        theme::description_foreground()
                    })
                    .child(status),
            )
            .child(
                crate::workbench::parts::action_button("disasm-search-close", icons::CLOSE)
                    .tooltip(|w, cx| Tooltip::new("Close (Escape)").build(w, cx))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.close_search(window, cx)
                    })),
            )
    }

    fn render_listing(
        &mut self,
        cpu: &pb::Cpu,
        digits: usize,
        pc: Option<u64>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let palette = code_colors::current();
        let breakpoints: HashMap<u64, bool> = target::console(cx)
            .map(|c| {
                c.breakpoints
                    .iter()
                    .filter(|b| b.cpu == cpu.id && b.kind == pb::BreakpointKind::Execute as i32)
                    .filter_map(|b| Some((b.address.as_ref()?.address, b.enabled)))
                    .collect()
            })
            .unwrap_or_default();
        // The selected branch's span: its target and the rows it jumps over are picked out (`selectedBranch`).
        let span = self
            .selected
            .and_then(|s| self.lines.iter().find(|l| l.address == s))
            .and_then(|l| {
                let target = l.target?;
                let branch = l.flow == pb::InstructionFlow::Branch as i32
                    || (l.flow == pb::InstructionFlow::Call as i32
                        && l.mnemonic.to_lowercase().starts_with('b'));
                branch.then(|| (target, l.address.min(target), l.address.max(target)))
            });
        let spaces = target::description(cx)
            .map(|d| d.spaces.clone())
            .unwrap_or_default();
        // The code space's I/O registers (the emulator's and the packs' register maps), named by the hardware layer.
        let code_regions: Vec<pb::Region> = spaces
            .iter()
            .find(|s| s.id == cpu.code_space)
            .map(|s| s.regions.clone())
            .unwrap_or_default();
        let is_register = move |v: u64| super::memory::register_at(&code_regions, v).is_some();
        let is_address = |v: u64| {
            is_register(v)
                || spaces.iter().any(|s| {
                    s.kind == pb::SpaceKind::CpuBus as i32
                        && s.regions.iter().any(|r| {
                            r.kind != pb::RegionKind::Io as i32
                                && v >= r.start
                                && v < r.start + r.length
                                && r.length >= 0x10000
                        })
                })
        };
        let paused = pc.is_some();
        let can_run_to = paused && has_capability(cx, "execution.run-to", Some(&cpu.id));
        let rows: Vec<pb::Instruction> = super::data_formats::apply(
            cx,
            &cpu.code_space,
            cpu.big_endian,
            self.lines.iter().take(self.rows).cloned().collect(),
        );
        // What labels say about each row: its name, a branch target's name, a function's signature, and the
        // addresses in its hint by name.
        let desc = target::description(cx).cloned();
        let code_space = cpu.code_space.clone();
        let key = |a: u64| {
            desc.as_ref()
                .map(|d| label_address(d, &code_space, a))
                .unwrap_or(a)
        };
        let named: Vec<RowLabels> = rows
            .iter()
            .map(|line| {
                let index = labels::labels(cx);
                let label = index.and_then(|l| l.at(&code_space, key(line.address)));
                let target_name = line.target.and_then(|t| {
                    index
                        .and_then(|l| l.near(&code_space, key(t), 0x1000))
                        .map(|(l, o)| label_text(l, o))
                });
                let own = label_sets::entry_at(cx, &code_space, key(line.address));
                let signature = own
                    .as_ref()
                    .filter(|(e, _)| e.type_name() == "Function")
                    .map(|(e, _)| label_sets::signature_of(e))
                    .unwrap_or_default();
                // Operands that are I/O register addresses (`mov r1, #0x04000000`), by the label naming them.
                let operand_names: HashMap<String, String> = operand_tokens(&line.operands)
                    .into_iter()
                    .filter(|(_, _, number)| *number)
                    .filter_map(|(t, _, _)| {
                        let v = number_value(&t)? as u64 & 0xffff_ffff;
                        if v < 0x10000 || !is_register(v) {
                            return None;
                        }
                        let (l, o) = index?.near(&code_space, key(v), HINT_LABEL_REACH)?;
                        Some((t, label_text(l, o)))
                    })
                    .collect();
                let hint = if !line.hint.is_empty() {
                    line.hint.clone()
                } else if let Some(n) = &target_name {
                    format!("→ {n}")
                } else {
                    let mut names: Vec<&String> = operand_names.values().collect();
                    names.sort();
                    names.dedup();
                    names
                        .into_iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let comment = [signature.clone(), hint]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("  ");
                // Addresses in the comment shown by the label that names them (small values are left as numbers).
                // A hint that names the address itself ("0x04000240 VRAMCNT_A") keeps the number.
                let raw = comment_tokens(&comment, &is_address);
                let tokens = raw
                    .iter()
                    .enumerate()
                    .map(|(i, (t, colour))| {
                        let value = (*colour == c(0xd4d4d4) && t.len() >= 8)
                            .then(|| u64::from_str_radix(&t[t.len() - 8..], 16).ok())
                            .flatten()
                            .filter(|v| *v >= 0x10000);
                        let name = value
                            .and_then(|v| {
                                index.and_then(|l| l.near(&code_space, key(v), HINT_LABEL_REACH))
                            })
                            .map(|(l, o)| label_text(l, o))
                            .filter(|n| {
                                !raw.get(i + 1).is_some_and(|(next, _)| names_next(next, n))
                            });
                        match name {
                            Some(n) => (n, palette.label),
                            None => (t.clone(), *colour),
                        }
                    })
                    .collect();
                RowLabels {
                    name: label.map(|l| l.label.name.clone()),
                    tip: label.map(|l| {
                        [
                            l.label.name.clone(),
                            own.as_ref()
                                .and_then(|(e, _)| e.comment.clone())
                                .unwrap_or_default(),
                            signature,
                            l.source.clone(),
                        ]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                    }),
                    target_name,
                    comment,
                    tokens,
                    operand_names,
                }
            })
            .collect();
        let can_label = cpu.code_space == label_sets::EE_SPACE;
        let selected = self.selected;
        let matches: Vec<u64> = self
            .search_state
            .as_ref()
            .map(|s| s.matches.clone())
            .unwrap_or_default();
        let search_at = self.search_at;
        // Whether a match falls in [address, address + size).
        let has_match = |address: u64, size: u64| {
            let k = matches.partition_point(|&m| m < address);
            k < matches.len() && matches[k] < address + size
        };
        let big_endian = cpu.big_endian;
        let isa = cpu.isa.clone();
        // Variable-length code shows its bytes spaced, so the column fits five of them.
        let word_width = if variable_length(&isa) { 15. } else { 10. } * CH;
        let mut out = Vec::with_capacity(rows.len());
        for (line, named) in rows.into_iter().zip(named) {
            let address = line.address;
            let size = line.bytes.len().max(1) as u64;
            let current = pc == Some(address);
            let is_selected = selected == Some(address);
            let bp = breakpoints.get(&address).copied();
            let on_path = span.is_some_and(|(_, low, high)| address > low && address < high);
            let is_target = span.is_some_and(|(t, _, _)| address == t) && !is_selected;
            let is_match = has_match(address, size);
            let is_current_match = search_at.is_some_and(|m| m >= address && m < address + size);
            let target_address = line.target;
            let flow =
                pb::InstructionFlow::try_from(line.flow).unwrap_or(pb::InstructionFlow::Normal);
            let op_colour: Rgba = match flow {
                pb::InstructionFlow::Branch
                | pb::InstructionFlow::Jump
                | pb::InstructionFlow::Call
                | pb::InstructionFlow::Return => palette.branch,
                pb::InstructionFlow::Invalid => theme::description_foreground(),
                _ => palette.mnemonic,
            };
            let bg: Option<Rgba> = if is_selected && current {
                Some(c(0x6a5000))
            } else if is_selected {
                Some(c(0x264f78))
            } else if current {
                Some(c(0x4a3800))
            } else if bp.is_some() {
                Some(c(0x3a1414))
            } else if is_current_match {
                Some(c(0x4e3c1e))
            } else if is_match {
                Some(c(0x613214))
            } else if is_target {
                Some(c(0x2f3233))
            } else if on_path {
                Some(rgba(0x2a2d2e76))
            } else {
                None
            };
            let bar: Option<Rgba> = if is_current_match {
                Some(c(0xd7ba7d))
            } else if is_target {
                Some(rgba(0xd4d4d45c))
            } else if on_path {
                Some(rgba(0xd4d4d438))
            } else {
                None
            };
            let cpu_id = cpu.id.clone();
            let cpu_menu = cpu.id.clone();
            let space = cpu.code_space.clone();
            let line_text = format!(
                "{address:0digits$X}  {}{}",
                line.text,
                if named.comment.is_empty() {
                    String::new()
                } else {
                    format!("  ; {}", named.comment)
                }
            );
            let has_label = named.name.is_some();
            let operands = operand_tokens(&line.operands);
            let branch = flow == pb::InstructionFlow::Branch && target_address.is_some();
            let comment = named.tokens;
            let comment_tip = named.comment.clone();
            let weak = cx.entity().downgrade();
            let gutter_group: SharedString = format!("cd-gutter-{address:x}").into();
            let row = div()
                .id(SharedString::from(format!("cd-{address:x}")))
                .relative()
                .h(px(ROW))
                .pr(px(8.))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .when_some(bg, |d, bg| d.bg(bg))
                .when(bg.is_none(), |d| d.hover(|s| s.bg(rgba(0xffffff0d))))
                .when_some(bar, |d, bar| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(3.))
                            .bg(bar),
                    )
                })
                .child(
                    // The margin: breakpoint dot and PC arrow; a click toggles a breakpoint.
                    div()
                        .id(gutter_group.clone())
                        .group(gutter_group.clone())
                        .relative()
                        .w(px(18.))
                        .h_full()
                        .flex_none()
                        .child(
                            div()
                                .absolute()
                                .left(px(4.))
                                .top(px(5.))
                                .size(px(10.))
                                .rounded_full()
                                .bg(match bp {
                                    Some(true) => c(0xe05555),
                                    Some(false) => c(0x848484),
                                    None => rgba(0xe0555559),
                                })
                                .when(bp.is_none(), |d| {
                                    d.invisible()
                                        .group_hover(gutter_group.clone(), |s| s.visible())
                                }),
                        )
                        .when(current, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .left(px(4.))
                                    .top_0()
                                    .text_size(px(10.))
                                    .text_color(c(0xf0c040))
                                    .child("▶"),
                            )
                        })
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            target::toggle_breakpoint(cpu_id.clone(), address, cx);
                        }),
                )
                .child(
                    div()
                        .w(px(10. * CH))
                        .flex_none()
                        .text_color(palette.address)
                        .child(format!("{address:0digits$X}")),
                )
                .child(
                    div()
                        .w(px(word_width))
                        .flex_none()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(c(0xb4b4b4))
                        .child(word_text(&line.bytes, big_endian, &isa)),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("cd-label-{address:x}")))
                        .w(px(24. * CH))
                        .min_w_0()
                        .flex_shrink_1()
                        .overflow_hidden()
                        .text_color(palette.label)
                        .when_some(named.name.clone(), |d, name| d.child(name))
                        .when_some(named.tip.clone(), |d, tip| {
                            d.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                        }),
                )
                .child(
                    div()
                        .w(px(8. * CH))
                        .flex_none()
                        .text_color(op_colour)
                        .when(line.in_delay_slot, |d| d.opacity(0.8))
                        .when(flow == pb::InstructionFlow::Invalid, |d| d.italic())
                        .child(line.mnemonic.clone()),
                )
                .child(
                    div()
                        .w(px(36. * CH))
                        .min_w_0()
                        .flex_shrink_1()
                        .flex()
                        .overflow_hidden()
                        .children(operands.into_iter().enumerate().map(
                            |(i, (t, colour, number))| {
                                let to = target_address.unwrap_or(0);
                                let is_target_number = number
                                    && target_address.is_some()
                                    && number_value(&t).is_some_and(|v| {
                                        v as u64 == to || (v as u64 & 0xffff_ffff) == to
                                    });
                                let text = t.replace(' ', "\u{a0}");
                                if is_target_number {
                                    let weak = weak.clone();
                                    div()
                                        .id(SharedString::from(format!(
                                            "cd-target-{address:x}-{i}"
                                        )))
                                        .text_color(palette.number)
                                        .tooltip({
                                            let tip = named
                                                .target_name
                                                .clone()
                                                .map(|n| format!("Go to {n}"))
                                                .unwrap_or_else(|| "Go to target".into());
                                            move |w, cx| Tooltip::new(tip.clone()).build(w, cx)
                                        })
                                        .cursor_pointer()
                                        .hover(|s| s.underline())
                                        .child(text)
                                        .on_click(move |_, _, cx| {
                                            cx.stop_propagation();
                                            let _ = weak.update(cx, |this, cx| this.go_to(to, cx));
                                        })
                                        .into_any_element()
                                } else if let Some(name) = named.operand_names.get(&t) {
                                    let tip = format!("{name} (I/O register)");
                                    div()
                                        .id(SharedString::from(format!(
                                            "cd-register-{address:x}-{i}"
                                        )))
                                        .text_color(palette.special)
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(tip.clone()).build(w, cx)
                                        })
                                        .child(text)
                                        .into_any_element()
                                } else {
                                    div().text_color(colour).child(text).into_any_element()
                                }
                            },
                        ))
                        .when(branch, |d| {
                            d.child(div().text_color(palette.comment).child(format!(
                                "\u{a0}({})",
                                branch_distance(address, target_address.unwrap_or(0), size)
                            )))
                        }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("cd-comment-{address:x}")))
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .overflow_hidden()
                        .when(!comment_tip.is_empty(), |d| {
                            d.tooltip(move |w, cx| Tooltip::new(comment_tip.clone()).build(w, cx))
                        })
                        .when(!comment.is_empty(), |d| {
                            d.child(div().text_color(c(0x737980)).child(";\u{a0}"))
                                .children(comment.into_iter().map(|(t, colour)| {
                                    div().text_color(colour).child(t.replace(' ', "\u{a0}"))
                                }))
                        }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.selected = Some(address);
                    this.focus.focus(window, cx);
                    cx.notify();
                }))
                .context_menu(move |menu, _, cx| {
                    let has_bp = target::breakpoint_at(cx, &cpu_menu, address).is_some();
                    let (cpu_a, cpu_b) = (cpu_menu.clone(), cpu_menu.clone());
                    let (weak_a, weak_b, weak_c, weak_d) =
                        (weak.clone(), weak.clone(), weak.clone(), weak.clone());
                    let (space, text) = (space.clone(), line_text.clone());
                    menu.item(
                        PopupMenuItem::new(if has_bp {
                            "Remove Breakpoint"
                        } else {
                            "Set Breakpoint"
                        })
                        .on_click(move |_, _, cx| {
                            target::toggle_breakpoint(cpu_a.clone(), address, cx)
                        }),
                    )
                    .item(
                        PopupMenuItem::new("Run to Here")
                            .disabled(!can_run_to)
                            .on_click(move |_, _, cx| target::run_to(cpu_b.clone(), address, cx)),
                    )
                    .item(
                        PopupMenuItem::new("Set PC Here")
                            .disabled(!paused)
                            .on_click(move |_, _, cx| {
                                let _ = weak_a.update(cx, |this, cx| this.set_pc(address, cx));
                            }),
                    )
                    .item(
                        PopupMenuItem::new("Edit Instruction…").on_click(move |_, window, cx| {
                            let _ =
                                weak_d.update(cx, |this, cx| this.open_edit(address, window, cx));
                        }),
                    )
                    .item(
                        PopupMenuItem::new("Hook Here…")
                            .disabled(super::cheats::console_id(cx) != "ps2")
                            .on_click(move |_, window, cx| {
                                super::hook_wizard::show(Some(address as u32), window, cx)
                            }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("Go to Target Address")
                            .disabled(target_address.is_none())
                            .on_click(move |_, _, cx| {
                                if let Some(to) = target_address {
                                    let _ = weak_b.update(cx, |this, cx| this.go_to(to, cx));
                                }
                            }),
                    )
                    .item(PopupMenuItem::new("Show as Word").on_click({
                        let space = space.clone();
                        move |_, _, cx| {
                            let _ = super::data_formats::set(cx, &space, address, 4, "word");
                        }
                    }))
                    .item(PopupMenuItem::new("Show as Float").on_click({
                        let space = space.clone();
                        move |_, _, cx| {
                            let _ = super::data_formats::set(cx, &space, address, 4, "float");
                        }
                    }))
                    .item(PopupMenuItem::new("Show as Text").on_click({
                        let space = space.clone();
                        move |_, _, cx| {
                            let _ = super::data_formats::set(cx, &space, address, 4, "text");
                        }
                    }))
                    .item(PopupMenuItem::new("Show as Code").on_click({
                        let space = space.clone();
                        move |_, _, cx| {
                            let _ = super::data_formats::set(cx, &space, address, 4, "code");
                        }
                    }))
                    .separator()
                    .item(
                        PopupMenuItem::new("Ask Claude About This Function").on_click(
                            move |_, window, cx| {
                                super::ai_studio::ask_claude(
                                    format!(
                                        "What does the function at {address:08X} do? Read it with code_listing (function: true), see who calls it with code_callers and what it calls with code_callgraph, and check the labels there with label_at. Explain it, suggest names for it and the data it uses, and add the labels with label_add once you are sure."
                                    ),
                                    window,
                                    cx,
                                )
                            },
                        ),
                    )
                    .item(
                        PopupMenuItem::new("Find References").on_click(move |_, window, cx| {
                            let _ = weak_c
                                .update(cx, |this, cx| this.find_references(address, window, cx));
                        }),
                    )
                    .item(
                        PopupMenuItem::new(if has_label {
                            "Rename Label…"
                        } else {
                            "Add Label…"
                        })
                        .disabled(!can_label)
                        .on_click(move |_, window, cx| edit_label(address, window, cx)),
                    )
                    .item(PopupMenuItem::new("Add to Label Manager…").on_click(
                        move |_, window, cx| super::label_manager::show(Some(address), window, cx),
                    ))
                    .item(
                        PopupMenuItem::new("Show in Memory").on_click(move |_, window, cx| {
                            super::memory::show(space.clone(), address, window, cx)
                        }),
                    )
                    .separator()
                    .item(
                        PopupMenuItem::new("Copy Address").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(format!(
                                "{address:0digits$X}"
                            )))
                        }),
                    )
                    .item(PopupMenuItem::new("Copy Line").on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
                    }))
                });
            out.push(row);
        }
        let bounds = self.bounds.clone();
        div()
            .id("disasm-lines")
            .key_context("Disassembly")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
            )
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .child(
                canvas(
                    move |b, window, _| {
                        // A new height fits a different number of rows: draw again with them.
                        if bounds.get().map(|old| old.size.height) != Some(b.size.height) {
                            window.refresh();
                        }
                        bounds.set(Some(b))
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(out)
    }

    fn render_registers(
        &mut self,
        cpu: &pb::Cpu,
        paused: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let group = self
            .reg_group
            .as_ref()
            .and_then(|g| cpu.register_groups.iter().find(|x| &x.id == g))
            .or(cpu.register_groups.first())
            .cloned();
        let values = target::console(cx)
            .and_then(|c| c.registers.get(&cpu.id).cloned())
            .unwrap_or_default();
        let previous = target::console(cx).and_then(|c| c.registers_previous.get(&cpu.id).cloned());
        let cpu_id = cpu.id.clone();
        let tabs: Vec<_> = cpu
            .register_groups
            .iter()
            .map(|g| {
                let id = g.id.clone();
                let name = g.name.clone();
                cd_tab(
                    SharedString::from(format!("reg-tab-{}", g.id)),
                    g.id.to_uppercase(),
                    group.as_ref().is_some_and(|x| x.id == g.id),
                    0,
                )
                .tooltip(move |w, cx| Tooltip::new(name.clone()).build(w, cx))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.reg_group = Some(id.clone());
                    cx.notify();
                }))
            })
            .collect();
        let list: Vec<_> = group
            .as_ref()
            .map(|g| {
                g.registers
                    .iter()
                    .map(|r| {
                        let value = values
                            .get(&r.id)
                            .map(|v| super::value_hex(v, r.bits))
                            .unwrap_or_default();
                        let changed = previous.as_ref().is_some_and(|p| {
                            p.get(&r.id).map(|v| v.bytes.clone())
                                != values.get(&r.id).map(|v| v.bytes.clone())
                        });
                        div()
                            .h(px(22.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(10.))
                            .px(px(12.))
                            .hover(|s| s.bg(rgba(0xffffff0d)))
                            .child(
                                div()
                                    .w(px(7. * CH))
                                    .flex_none()
                                    .overflow_hidden()
                                    .text_color(register_colour(&r.name).unwrap_or(c(0xd4d4d4)))
                                    .child(r.name.clone()),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(12.))
                                    .text_color(if changed { c(0xf48771) } else { c(0xc586c0) })
                                    .child(grouped_hex(&value)),
                            )
                    })
                    .collect()
            })
            .unwrap_or_default();
        div()
            .w(px(380.))
            .flex_none()
            .flex()
            .flex_col()
            .m(px(6.))
            .border_1()
            .border_color(panel_border())
            .rounded(px(4.))
            .bg(widget_bg())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .px(px(8.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(panel_border())
                    .children(tabs)
                    .child(div().flex_1())
                    .child(
                        crate::workbench::parts::action_button("regs-refresh", icons::REFRESH)
                            .tooltip(|w, cx| Tooltip::new("Refresh").build(w, cx))
                            .on_click(move |_, _, cx| {
                                target::refresh_cpu_registers(cpu_id.clone(), cx)
                            }),
                    ),
            )
            .when_some(group.as_ref(), |d, g| {
                d.child(
                    div()
                        .px(px(12.))
                        .pt(px(6.))
                        .pb(px(4.))
                        .font_family(theme::UI_FONT)
                        .text_size(px(10.5))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .text_color(theme::description_foreground())
                        .child(
                            format!(
                                "{}{}",
                                g.name,
                                if paused {
                                    ""
                                } else {
                                    " · running, a snapshot"
                                }
                            )
                            .to_uppercase(),
                        ),
                )
            })
            .child(
                div()
                    .id("regs-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .pb(px(6.))
                    .children(list),
            )
    }

    fn render_tools(&mut self, cpu: &pb::Cpu, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let bps: Vec<pb::Breakpoint> = target::console(cx)
            .map(|c| c.breakpoints.clone())
            .unwrap_or_default();
        let execute = bps
            .iter()
            .filter(|b| b.kind == pb::BreakpointKind::Execute as i32)
            .count();
        let watches = bps.len() - execute;
        let mut tabs = Vec::new();
        if has_capability(cx, "call-stack", Some(&cpu.id)) {
            tabs.push((Tab::CallStack, "Call Stack", 0));
        }
        if has_capability(cx, "threads", Some(&cpu.id)) {
            tabs.push((Tab::Threads, "Threads", 0));
        }
        tabs.push((Tab::Breakpoints, "Breakpoints", execute));
        if has_capability(cx, "breakpoints.memory", Some(&cpu.id)) {
            tabs.push((Tab::Watches, "Watches", watches));
        }
        if has_capability(cx, "modules", None) {
            tabs.push((Tab::Modules, "Modules", 0));
        }
        let current = if tabs.iter().any(|t| t.0 == self.tab) {
            self.tab
        } else {
            Tab::Breakpoints
        };
        let digits = Self::digits(cpu);
        let body: AnyElement = match current {
            Tab::Breakpoints | Tab::Watches => self.tools_breakpoints(bps, current, digits, cx),
            Tab::Modules => self.tools_modules(cx),
            Tab::Threads => self.tools_threads(cx),
            Tab::CallStack => self.tools_call_stack(cx),
        };
        let live = matches!(current, Tab::CallStack | Tab::Threads);
        let tab_buttons: Vec<_> = tabs
            .into_iter()
            .map(|(tab, name, count)| {
                cd_tab(
                    SharedString::from(format!("tools-{}", tab.key())),
                    name,
                    tab == current,
                    count,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.tab = tab;
                    this.tools_loaded = u64::MAX;
                    storage::set("disasm.tab", tab.key());
                    cx.notify();
                }))
            })
            .collect();
        div()
            .h(px(190.))
            .flex_none()
            .flex()
            .flex_col()
            .mx(px(6.))
            .mb(px(6.))
            .border_1()
            .border_color(panel_border())
            .rounded(px(4.))
            .bg(widget_bg())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .px(px(8.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(panel_border())
                    .children(tab_buttons)
                    .child(div().flex_1())
                    .when(live, |d| {
                        d.child(
                            crate::workbench::parts::action_button("tools-refresh", icons::REFRESH)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.tools_loaded = u64::MAX;
                                    cx.notify();
                                })),
                        )
                    }),
            )
            .child(
                div()
                    .id("tools-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
    }

    fn tools_breakpoints(
        &mut self,
        bps: Vec<pb::Breakpoint>,
        current: Tab,
        digits: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let list: Vec<pb::Breakpoint> = bps
            .into_iter()
            .filter(|b| {
                (b.kind == pb::BreakpointKind::Execute as i32) == (current == Tab::Breakpoints)
            })
            .collect();
        if list.is_empty() {
            return empty_note(if current == Tab::Breakpoints {
                "No breakpoints. Click the margin in Disassembly, or right-click memory to break on reads and writes."
            } else {
                "No watches. Right-click memory to break on reads and writes."
            });
        }
        let rows: Vec<_> = list
            .into_iter()
            .map(|b| {
                let id = b.id;
                let enabled = b.enabled;
                let kind = pb::BreakpointKind::try_from(b.kind)
                    .map(|k| {
                        k.as_str_name()
                            .trim_start_matches("BREAKPOINT_KIND_")
                            .to_lowercase()
                    })
                    .unwrap_or_default();
                let execute = kind == "execute";
                let address = b.address.as_ref().map(|a| a.address).unwrap_or(0);
                let weak = cx.entity().downgrade();
                div()
                    .id(SharedString::from(format!("tools-bp-{id}")))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(10.))
                    .when(!enabled, |d| d.opacity(0.55))
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(
                        div()
                            .id(SharedString::from(format!("tools-bp-on-{id}")))
                            .size(px(14.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .bg(theme::input_bg())
                            .border_1()
                            .border_color(theme::input_border())
                            .when(enabled, |d| d.child(icon(icons::CHECK, px(12.))))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                target::set_breakpoint_enabled(id, !enabled, cx)
                            }),
                    )
                    .child(
                        icon(
                            if execute {
                                icons::CIRCLE_FILLED
                            } else {
                                icons::EYE
                            },
                            px(14.),
                        )
                        .text_color(if execute {
                            c(0xe51400)
                        } else {
                            theme::foreground()
                        }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .gap(px(4.))
                            .when(!execute, |d| d.child(format!("{kind} ")))
                            .child(div().child(format!("{address:0digits$x}")))
                            .child(
                                div()
                                    .text_color(theme::description_foreground())
                                    .child(b.cpu.clone()),
                            ),
                    )
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child(b.hits.to_string()),
                    )
                    .child(
                        crate::workbench::parts::action_button(
                            SharedString::from(format!("tools-bp-x-{id}")),
                            icons::CLOSE,
                        )
                        .on_click(move |_, _, cx| target::remove_breakpoint(id, cx)),
                    )
                    .on_click(move |e: &ClickEvent, _, cx| {
                        if e.click_count() >= 2 && execute {
                            let _ = weak.update(cx, |this, cx| this.go_to(address, cx));
                        }
                    })
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .text_size(px(12.))
            .children(rows)
            .into_any_element()
    }

    fn tools_modules(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.modules.is_empty() {
            return empty_note("No modules are loaded yet.");
        }
        let cols = [
            ("Name", false, 150.),
            ("Version", false, 70.),
            ("CPU", false, 50.),
            ("Text", true, 100.),
            ("Text size", true, 80.),
            ("Data", true, 70.),
            ("BSS", true, 70.),
        ];
        let header = div()
            .flex()
            .children(cols.iter().map(|(n, r, w)| th(n, *r).w(px(*w))));
        let rows: Vec<_> = self
            .modules
            .iter()
            .map(|m| {
                let text = m
                    .sections
                    .iter()
                    .find(|s| s.name == "text")
                    .or(m.sections.first())
                    .and_then(|s| s.range.clone());
                let size = |name: &str| {
                    m.sections
                        .iter()
                        .find(|s| s.name == name)
                        .and_then(|s| s.range.as_ref())
                        .map(|r| r.length.to_string())
                        .unwrap_or_default()
                };
                let to = text.as_ref().map(|r| r.address);
                let weak = cx.entity().downgrade();
                div()
                    .id(SharedString::from(format!("module-{}", m.id)))
                    .flex()
                    .h(px(20.))
                    .items_center()
                    .text_size(px(11.5))
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(
                        div()
                            .w(px(150.))
                            .px(px(10.))
                            .text_color(c(0x4ec9b0))
                            .child(m.name.clone()),
                    )
                    .child(div().w(px(70.)).px(px(10.)).child(m.version.clone()))
                    .child(div().w(px(50.)).px(px(10.)).child(m.cpu.clone()))
                    .child(
                        div()
                            .w(px(100.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .text_color(c(0xc586c0))
                            .child(to.map(|a| format!("0x{a:08X}")).unwrap_or_default()),
                    )
                    .child(
                        div()
                            .w(px(80.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .child(size("text")),
                    )
                    .child(
                        div()
                            .w(px(70.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .child(size("data")),
                    )
                    .child(
                        div()
                            .w(px(70.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .child(size("bss")),
                    )
                    .on_click(move |_, _, cx| {
                        if let Some(to) = to {
                            let _ = weak.update(cx, |this, cx| this.go_to(to, cx));
                        }
                    })
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .child(header)
            .children(rows)
            .into_any_element()
    }

    fn tools_threads(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.threads.is_empty() {
            return empty_note(
                "No threads (the OS has not started any yet, or the target is running).",
            );
        }
        let header = div()
            .flex()
            .child(th("Id", false).w(px(60.)))
            .child(th("Name", false).w(px(150.)))
            .child(th("State", false).w(px(130.)))
            .child(th("PC", true).w(px(100.)))
            .child(th("Priority", true).w(px(80.)));
        let rows: Vec<_> = self
            .threads
            .iter()
            .map(|t| {
                let state = pb::ThreadState::try_from(t.state)
                    .map(|s| {
                        s.as_str_name()
                            .trim_start_matches("THREAD_STATE_")
                            .to_lowercase()
                    })
                    .unwrap_or_default();
                let colour: Rgba = match state.as_str() {
                    "running" => c(0x89d185),
                    "waiting" | "waiting_suspended" => c(0xd7ba7d),
                    _ => theme::description_foreground(),
                };
                let pc = t.pc;
                let weak = cx.entity().downgrade();
                div()
                    .id(SharedString::from(format!("thread-{}", t.id)))
                    .flex()
                    .h(px(20.))
                    .items_center()
                    .text_size(px(11.5))
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(div().w(px(60.)).px(px(10.)).child(t.id.clone()))
                    .child(
                        div()
                            .w(px(150.))
                            .px(px(10.))
                            .text_color(c(0x4ec9b0))
                            .child(t.name.clone()),
                    )
                    .child(
                        div()
                            .w(px(130.))
                            .px(px(10.))
                            .text_color(colour)
                            .child(state.replace('_', " ")),
                    )
                    .child(
                        div()
                            .w(px(100.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .text_color(c(0xc586c0))
                            .child(format!("{pc:08X}")),
                    )
                    .child(
                        div()
                            .w(px(80.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .child(t.priority.to_string()),
                    )
                    .on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.go_to(pc, cx));
                    })
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .child(header)
            .children(rows)
            .into_any_element()
    }

    fn tools_call_stack(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.frames.is_empty() {
            return empty_note("No call stack: pause to see it.");
        }
        let header = div()
            .flex()
            .child(th("#", true).w(px(40.)))
            .child(th("Function", false).w(px(220.)))
            .child(th("PC", true).w(px(100.)))
            .child(th("SP", true).w(px(100.)))
            .child(th("Frame", true).w(px(70.)));
        let rows: Vec<_> = self
            .frames
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let pc = f.pc;
                let name = if f.function_name.is_empty() {
                    f.function
                        .map(|a| format!("{a:08X}"))
                        .unwrap_or_else(|| "?".into())
                } else {
                    f.function_name.clone()
                };
                let weak = cx.entity().downgrade();
                div()
                    .id(("frame", i))
                    .flex()
                    .h(px(20.))
                    .items_center()
                    .text_size(px(11.5))
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(
                        div()
                            .w(px(40.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .child(i.to_string()),
                    )
                    .child(
                        div()
                            .w(px(220.))
                            .px(px(10.))
                            .text_color(c(0x4ec9b0))
                            .child(name),
                    )
                    .child(
                        div()
                            .w(px(100.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .text_color(c(0xc586c0))
                            .child(format!("{pc:08X}")),
                    )
                    .child(
                        div()
                            .w(px(100.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .child(format!("{:08X}", f.sp)),
                    )
                    .child(
                        div()
                            .w(px(70.))
                            .px(px(10.))
                            .flex()
                            .justify_end()
                            .child(f.frame_size.to_string()),
                    )
                    .on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.go_to(pc, cx));
                    })
            })
            .collect();
        div()
            .flex()
            .flex_col()
            .child(header)
            .children(rows)
            .into_any_element()
    }
}

/// Three rows of memory around the line in focus, its bytes picked out (`HexStrip`).
fn render_strip(strip: &Strip, focus: u64, length: u64, digits: usize) -> impl IntoElement + use<> {
    let on = move |a: u64| a >= focus && a < focus + length;
    let byte_cell = |i: u64, text: String, highlighted: bool, head: bool| {
        div()
            .w(px(2.6 * CH))
            .flex_none()
            .flex()
            .justify_center()
            .rounded(px(2.))
            .when(i.is_multiple_of(4), |d| d.ml(px(1.2 * CH)))
            .when(highlighted, |d| d.bg(c(0x1f6f9f)).text_color(c(0xffffff)))
            .when(!highlighted, |d| {
                d.text_color(if head {
                    theme::description_foreground()
                } else {
                    c(0xd4d4d4)
                })
            })
            .child(text)
    };
    let header = div()
        .h(px(17.))
        .flex()
        .items_center()
        .pl(px(12.))
        .text_size(px(10.5))
        .text_color(theme::description_foreground())
        .child(
            div()
                .w(px(11. * CH))
                .flex_none()
                .text_color(c(0x858585))
                .child(format!("{:0digits$X}", strip.start)),
        )
        .children((0..STRIP).map(|i| byte_cell(i, format!("+{i:x}"), false, true)))
        .child(div().ml(px(2. * CH)).child("ASCII"));
    let rows: Vec<_> = (0..STRIP_ROWS)
        .map(|r| {
            let row_start = strip.start + r * STRIP;
            let bytes: Vec<Option<u8>> = (0..STRIP)
                .map(|i| strip.bytes.get((r * STRIP + i) as usize).copied())
                .collect();
            div()
                .h(px(19.))
                .flex()
                .items_center()
                .pl(px(12.))
                .whitespace_nowrap()
                .child(
                    div()
                        .w(px(11. * CH))
                        .flex_none()
                        .text_color(c(0x858585))
                        .child(format!("{row_start:0digits$X}")),
                )
                .children(bytes.iter().enumerate().map(|(i, b)| {
                    byte_cell(
                        i as u64,
                        b.map(|b| format!("{b:02X}")).unwrap_or_else(|| "??".into()),
                        on(row_start + i as u64),
                        false,
                    )
                }))
                .child(
                    div()
                        .ml(px(2. * CH))
                        .flex()
                        .text_color(c(0xce9178))
                        .children(bytes.iter().enumerate().map(|(i, b)| {
                            let ch = b
                                .map(|b| {
                                    if (0x20..0x7f).contains(&b) {
                                        b as char
                                    } else {
                                        '.'
                                    }
                                })
                                .unwrap_or(' ');
                            div()
                                .when(on(row_start + i as u64), |d| {
                                    d.bg(c(0x1f6f9f)).text_color(c(0xffffff))
                                })
                                .child(ch.to_string())
                        })),
                )
        })
        .collect();
    div()
        .flex_none()
        .pt(px(4.))
        .pb(px(6.))
        .bg(strip_bg())
        .border_b_1()
        .border_color(panel_border())
        .text_size(px(12.))
        .child(header)
        .children(rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_a_hint_that_already_names_its_address() {
        assert!(names_next(" VRAMCNT_A] ← r2 (= 0x83)", "VRAMCNT_A"));
        assert!(names_next(" IME", "IME"));
        assert!(!names_next(" IMEX", "IME"));
        assert!(!names_next(" = 0x00000001", "IME"));
    }

    #[test]
    fn colours_operands_by_register_role() {
        let tokens = operand_tokens("sp, 0x10(ra)");
        let texts: Vec<&str> = tokens.iter().map(|(t, _, _)| t.as_str()).collect();
        assert_eq!(texts, ["sp", ",", " ", "0x10", "(", "ra", ")"]);
        assert_eq!(tokens[0].1, rgb(0xdcdcaa));
        assert_eq!(tokens[3].1, rgb(0xd7ba7d));
        assert!(tokens[3].2);
        assert_eq!(tokens[5].1, rgb(0xff6b7a));
    }

    #[test]
    fn reads_and_writes_the_editors_bytes() {
        assert_eq!(
            edit_bytes_text(&[0x05, 0x00, 0x02, 0x24], false, "mips-r5900"),
            "24020005"
        );
        assert_eq!(
            edit_bytes_text(&[0x8b, 0x4c, 0x24, 0x04], false, "x86"),
            "8B 4C 24 04"
        );
        assert_eq!(edit_bytes_text(&[0x70, 0x47], false, "thumb"), "70 47");
        assert_eq!(
            parse_edit_bytes("0x24020005", false, "mips-r5900"),
            Some(vec![0x05, 0x00, 0x02, 0x24])
        );
        assert_eq!(
            parse_edit_bytes("05 00 02 24", false, "mips-r5900"),
            Some(vec![0x05, 0x00, 0x02, 0x24])
        );
        assert_eq!(
            parse_edit_bytes("8B4C2404", false, "x86"),
            Some(vec![0x8b, 0x4c, 0x24, 0x04])
        );
        assert_eq!(parse_edit_bytes("8B4C240", false, "x86"), None);
        assert_eq!(parse_edit_bytes("zz", false, "x86"), None);
        assert_eq!(parse_edit_bytes("", false, "x86"), None);
    }

    #[test]
    fn formats_words_distances_and_registers_as_code_designer() {
        assert_eq!(
            word_text(&[0x08, 0x00, 0xe0, 0x03], false, "mips-r5900"),
            "03E00008"
        );
        assert_eq!(
            word_text(&[0x8b, 0x4c, 0x24, 0x04], false, "x86"),
            "8B 4C 24 04"
        );
        assert_eq!(word_text(&[0xde, 0xc1], false, "x86"), "DE C1");
        assert_eq!(branch_distance(0x100, 0x11c, 4), "+7▼");
        assert_eq!(branch_distance(0x100, 0xf4, 4), "-3▲");
        assert_eq!(
            grouped_hex("0000000000000001ffffffff00000000"),
            "00000000_00000001_FFFFFFFF_00000000"
        );
        assert_eq!(parse_address("0x00100000"), Some(0x100000));
        assert_eq!(number_value("-5"), Some(-5));
    }

    #[test]
    fn colours_hint_comments() {
        let tokens = comment_tokens("→ 0x00081FC0 [TAKEN] [loop] a0 = 0x10", &|_| true);
        let find = |t: &str| tokens.iter().find(|(x, _)| x == t).map(|(_, c)| *c);
        assert_eq!(find("→"), Some(rgb(0x8b949e)));
        assert_eq!(find("0x00081FC0"), Some(rgb(0xd4d4d4)));
        assert_eq!(find("[TAKEN]"), Some(rgb(0x89d185)));
        assert_eq!(find("0x10"), Some(rgb(0xa8afb8)));
    }
}
