//! The Cheat Scanner (`web/src/contrib/console/scanner.ts`, `scannerEditor.tsx`), as Code Designer's: a Cheat
//! Engine-style first scan / next scan for values in memory, run in the emulator (CDP's Search, so memory never leaves
//! it), with the results' values now, write a value, open an address in Memory, copy results as cheat codes, and look
//! for pointer chains that lead to a result. The page says which step comes next, and keeps the results and the saved
//! addresses beside each other (one above the other in a narrow tab), each scrolling by itself.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{
    App, AppContext, AsyncApp, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Task, Window,
    component::input::{Input, InputEvent, InputState},
    component::menu::{DropdownMenu, PopupMenuItem},
    component::tooltip::Tooltip,
    component::{Disableable, Sizable},
    div,
    prelude::FluentBuilder,
    px, relative, rgb,
};

use super::{
    cdp::{self, pb},
    no_emulator,
    saved_addresses::{self, Saved},
    target,
};
use crate::{
    base::icons::{self, icon},
    theme,
    workbench::{
        page::{self, muted, problem, section_title, tool},
        parts, quick_input,
    },
};

pub const SCANNER: &str = "console.scanner";
const PAGE: u32 = 100;

// ── The model ───────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScanType {
    U8,
    U16,
    U32,
    U64,
    I8,
    I16,
    I32,
    I64,
    F32,
    F64,
    Text,
    Bytes,
}

pub const TYPES: [(ScanType, &str); 12] = [
    (ScanType::U8, "Byte (u8)"),
    (ScanType::U16, "2 bytes (u16)"),
    (ScanType::U32, "4 bytes (u32)"),
    (ScanType::U64, "8 bytes (u64)"),
    (ScanType::I8, "Signed byte (i8)"),
    (ScanType::I16, "Signed 2 bytes (i16)"),
    (ScanType::I32, "Signed 4 bytes (i32)"),
    (ScanType::I64, "Signed 8 bytes (i64)"),
    (ScanType::F32, "Float"),
    (ScanType::F64, "Double"),
    (ScanType::Text, "Text"),
    (ScanType::Bytes, "Byte pattern"),
];

impl ScanType {
    pub fn size(self) -> usize {
        match self {
            ScanType::U8 | ScanType::I8 => 1,
            ScanType::U16 | ScanType::I16 => 2,
            ScanType::U32 | ScanType::I32 | ScanType::F32 => 4,
            ScanType::U64 | ScanType::I64 | ScanType::F64 => 8,
            ScanType::Text | ScanType::Bytes => 0,
        }
    }

    fn signed(self) -> bool {
        matches!(
            self,
            ScanType::I8 | ScanType::I16 | ScanType::I32 | ScanType::I64
        )
    }

    pub fn is_pattern(self) -> bool {
        matches!(self, ScanType::Text | ScanType::Bytes)
    }

    fn wire(self) -> pb::ScanValueType {
        match self {
            ScanType::U8 => pb::ScanValueType::U8,
            ScanType::U16 => pb::ScanValueType::U16,
            ScanType::U32 => pb::ScanValueType::U32,
            ScanType::U64 => pb::ScanValueType::U64,
            ScanType::I8 => pb::ScanValueType::I8,
            ScanType::I16 => pb::ScanValueType::I16,
            ScanType::I32 => pb::ScanValueType::I32,
            ScanType::I64 => pb::ScanValueType::I64,
            ScanType::F32 => pb::ScanValueType::F32,
            ScanType::F64 => pb::ScanValueType::F64,
            ScanType::Text => pb::ScanValueType::String,
            ScanType::Bytes => pb::ScanValueType::Bytes,
        }
    }

    pub fn label(self) -> &'static str {
        TYPES
            .iter()
            .find(|t| t.0 == self)
            .map(|t| t.1)
            .unwrap_or("")
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Compare {
    Equal,
    NotEqual,
    Greater,
    Less,
    Between,
    Unknown,
    Changed,
    Unchanged,
    Increased,
    Decreased,
    IncreasedBy,
    DecreasedBy,
}

/// Each comparison: its label, whether a first scan and a next scan take it, and how many values it needs.
pub const COMPARES: [(Compare, &str, bool, bool, usize); 12] = [
    (Compare::Equal, "Exact value", true, true, 1),
    (Compare::NotEqual, "Not equal to", true, true, 1),
    (Compare::Greater, "Bigger than", true, true, 1),
    (Compare::Less, "Smaller than", true, true, 1),
    (Compare::Between, "Between", true, true, 2),
    (Compare::Unknown, "Unknown initial value", true, false, 0),
    (Compare::Changed, "Changed", false, true, 0),
    (Compare::Unchanged, "Unchanged", false, true, 0),
    (Compare::Increased, "Increased", false, true, 0),
    (Compare::Decreased, "Decreased", false, true, 0),
    (Compare::IncreasedBy, "Increased by", false, true, 1),
    (Compare::DecreasedBy, "Decreased by", false, true, 1),
];

impl Compare {
    fn wire(self) -> pb::ScanComparison {
        match self {
            Compare::Equal => pb::ScanComparison::Equal,
            Compare::NotEqual => pb::ScanComparison::NotEqual,
            Compare::Greater => pb::ScanComparison::Greater,
            Compare::Less => pb::ScanComparison::Less,
            Compare::Between => pb::ScanComparison::Between,
            Compare::Unknown => pb::ScanComparison::Unknown,
            Compare::Changed => pb::ScanComparison::Changed,
            Compare::Unchanged => pb::ScanComparison::Unchanged,
            Compare::Increased => pb::ScanComparison::Increased,
            Compare::Decreased => pb::ScanComparison::Decreased,
            Compare::IncreasedBy => pb::ScanComparison::IncreasedBy,
            Compare::DecreasedBy => pb::ScanComparison::DecreasedBy,
        }
    }

    fn info(self) -> (&'static str, bool, bool, usize) {
        let c = COMPARES.iter().find(|c| c.0 == self).unwrap();
        (c.1, c.2, c.3, c.4)
    }

    /// Text and byte patterns compare only these ways.
    fn fits_patterns(self) -> bool {
        matches!(
            self,
            Compare::Equal | Compare::NotEqual | Compare::Changed | Compare::Unchanged
        )
    }
}

/// A typed value as bytes in the given order (a search's `Value` is always little-endian; memory has the space's
/// own order): integers in decimal, or hex with 0x (or when `hex` is set),
/// negative ones as two's complement; floats in decimal; text as Latin-1; byte patterns as hex pairs.
pub fn encode_value(
    text: &str,
    t: ScanType,
    hex: bool,
    big_endian: bool,
) -> Result<Vec<u8>, String> {
    let s = text.trim();
    match t {
        ScanType::Text => {
            if text.is_empty() {
                return Err("Type the text to look for.".into());
            }
            return Ok(text.chars().map(|c| (c as u32 & 0xff) as u8).collect());
        }
        ScanType::Bytes => {
            let digits: String = s
                .trim_start_matches("0x")
                .chars()
                .filter(|c| !c.is_whitespace() && *c != ',')
                .collect();
            if digits.is_empty()
                || digits.len() % 2 == 1
                || !digits.chars().all(|c| c.is_ascii_hexdigit())
            {
                return Err("A byte pattern is pairs of hex digits: DE AD BE EF.".into());
            }
            return Ok((0..digits.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).unwrap())
                .collect());
        }
        _ => {}
    }
    let size = t.size();
    let mut out = match t {
        ScanType::F32 => s
            .parse::<f32>()
            .map_err(|_| format!("{text} is not a number."))?
            .to_le_bytes()
            .to_vec(),
        ScanType::F64 => s
            .parse::<f64>()
            .map_err(|_| format!("{text} is not a number."))?
            .to_le_bytes()
            .to_vec(),
        _ => {
            let negative = s.starts_with('-');
            let body = s.trim_start_matches('-').trim();
            let as_hex = hex || body.to_lowercase().starts_with("0x");
            let digits = body.trim_start_matches("0x").trim_start_matches("0X");
            let n = if as_hex {
                u128::from_str_radix(digits, 16)
            } else {
                digits.parse::<u128>()
            }
            .map_err(|_| {
                format!(
                    "{text} is not {} number.",
                    if as_hex { "a hex" } else { "a whole" }
                )
            })?;
            let bits = (size * 8) as u32;
            let max = if t.signed() {
                (1u128 << (bits - 1)) - 1
            } else {
                (1u128 << bits) - 1
            };
            let min = if t.signed() || negative {
                1u128 << (bits - 1)
            } else {
                0
            };
            if (!negative && n > max) || (negative && n > min) {
                return Err(format!(
                    "{text} does not fit in {size} byte{}.",
                    if size == 1 { "" } else { "s" }
                ));
            }
            let value = if negative {
                (n as i128).wrapping_neg() as u128
            } else {
                n
            };
            value.to_le_bytes()[..size].to_vec()
        }
    };
    if big_endian {
        out.reverse();
    }
    Ok(out)
}

/// A value's bytes shown as its type: decimal (or hex) integers, floats, text, or hex bytes.
pub fn format_value(bytes: &[u8], t: ScanType, hex: bool, big_endian: bool) -> String {
    match t {
        ScanType::Text => {
            return bytes
                .iter()
                .map(|b| {
                    if (0x20..0x7f).contains(b) || *b >= 0xa0 {
                        *b as char
                    } else {
                        '·'
                    }
                })
                .collect();
        }
        ScanType::Bytes => {
            return bytes
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
        }
        _ => {}
    }
    let size = t.size();
    if bytes.len() < size {
        return String::new();
    }
    let mut le = bytes[..size].to_vec();
    if big_endian {
        le.reverse();
    }
    let mut buf = [0u8; 16];
    buf[..size].copy_from_slice(&le);
    let n = u128::from_le_bytes(buf);
    match t {
        ScanType::F32 => f32::from_le_bytes(le[..4].try_into().unwrap()).to_string(),
        ScanType::F64 => f64::from_le_bytes(le[..8].try_into().unwrap()).to_string(),
        _ if hex => format!("0x{n:0width$X}", width = size * 2),
        _ if t.signed() => {
            let shift = 128 - size * 8;
            (((n << shift) as i128) >> shift).to_string()
        }
        _ => n.to_string(),
    }
}

// ── The steps ───────────────────────────────────────────────────────────────

const STEPS: [&str; 3] = [
    "Choose the type and value",
    "Change it in the game",
    "Next scan",
];

/// What to do now, given what the scan so far found (None: there is none yet).
fn next_step(results: Option<u64>) -> String {
    match results {
        None => "Type what the value is in the game now, then First Scan. Not a number you can see (a health bar)? Choose Unknown initial value.".into(),
        Some(0) => "Nothing is left. Undo Scan and compare another way, or start a New Scan with another type.".into(),
        Some(n @ 1..=10) => format!(
            "{} left: write another value to {} (the pencil) and see whether the game follows, then keep the right one with +.",
            if n == 1 { "One address is".into() } else { format!("{n} addresses are") },
            if n == 1 { "it" } else { "each" },
        ),
        Some(_) => "Make the value change in the game, say how it changed (or type what it is now), then Next Scan. Again, until few are left.".into(),
    }
}

/// Below this width the saved addresses go under the results.
const NARROW: f32 = 860.;

fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    move |window, cx| Tooltip::new(text).build(window, cx)
}

/// A button in a row of results or saved addresses.
fn row_button(
    id: String,
    glyph: icons::Glyph,
    about: &'static str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    parts::action_button(id, glyph)
        .cursor_pointer()
        .tooltip(tip(about))
}

// ── The editor ──────────────────────────────────────────────────────────────

/// A running search: what it looks for, and how far it got.
struct Session {
    /// The connection it runs in: the emulator forgets it when it goes.
    run: u64,
    t: ScanType,
    space: String,
    hex: bool,
    results: u64,
    scans: u32,
    message: String,
}

pub struct Scanner {
    focus: FocusHandle,
    value: Entity<InputState>,
    value2: Entity<InputState>,
    t: ScanType,
    compare: Compare,
    hex: bool,
    aligned: bool,
    space: String,
    session: Option<Session>,
    rows: Vec<pb::SearchResult>,
    offset: u64,
    busy: Option<String>,
    problem: Option<String>,
    pointers: Option<(u64, Result<Vec<String>, String>)>,
    width: Rc<Cell<f32>>,
    _poll: Task<()>,
    _subscriptions: [Subscription; 2],
}

impl Scanner {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let value = cx.new(|cx| InputState::new(window, cx).placeholder("Value"));
        let value2 = cx.new(|cx| InputState::new(window, cx).placeholder("and"));
        let enter = |input: &Entity<InputState>, cx: &mut Context<Self>| {
            cx.subscribe(input, |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) && this.busy.is_none() {
                    this.scan(cx)
                }
            })
        };
        let subscriptions = [enter(&value, cx), enter(&value2, cx)];
        // The values now, while results show.
        let poll = cx.spawn(async move |this, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update(cx, |this, cx| {
                        this.follow_run(cx);
                        if target::is_connected(cx) {
                            super::saved_addresses::read(cx);
                        }
                        if this.session.is_some() && this.busy.is_none() && target::is_connected(cx)
                        {
                            this.page(this.offset, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        Self {
            focus: cx.focus_handle(),
            value,
            value2,
            t: ScanType::U32,
            compare: Compare::Equal,
            hex: false,
            aligned: true,
            space: String::new(),
            session: None,
            rows: Vec::new(),
            offset: 0,
            busy: None,
            problem: None,
            pointers: None,
            width: Rc::new(Cell::new(f32::MAX)),
            _poll: poll,
            _subscriptions: subscriptions,
        }
    }

    fn spaces(cx: &App) -> Vec<pb::MemorySpace> {
        target::description(cx)
            .map(|d| {
                d.spaces
                    .iter()
                    .filter(|s| {
                        s.size > 0 && s.size <= 64 << 20 && s.kind != pb::SpaceKind::Io as i32
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn big_endian(&self, cx: &App) -> bool {
        let id = self
            .session
            .as_ref()
            .map(|s| s.space.clone())
            .unwrap_or_else(|| self.space.clone());
        Self::spaces(cx).iter().any(|s| s.id == id && s.big_endian)
    }

    /// Lets go of a scan whose emulator is gone (closed, restarted, or another one attached).
    fn follow_run(&mut self, cx: &mut Context<Self>) {
        let run = target::generation(cx);
        if self.session.as_ref().is_some_and(|s| s.run != run) {
            self.forget();
            self.problem =
                Some("The emulator was restarted, so its scan is gone. Start a new one.".into());
            cx.notify();
        }
    }

    fn page(&mut self, at: u64, cx: &mut Context<Self>) {
        let Some(cdp) = target::connection(cx) else {
            return;
        };
        let scans = self.session.as_ref().map(|s| (s.run, s.scans));
        let task = cdp::run(async move {
            cdp.search_client()
                .results(pb::SearchResultsRequest {
                    offset: at,
                    limit: PAGE,
                })
                .await
        });
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            if let Ok(Ok(r)) = task.await {
                let _ = this.update(cx, |this, cx| {
                    // Another page, or another scan, was asked for since.
                    let scans_now = this.session.as_ref().map(|s| (s.run, s.scans));
                    if this.offset != at || scans_now != scans {
                        return;
                    }
                    this.rows = r.into_inner().results;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn values(&self, cx: &App) -> Result<(Option<pb::Value>, Option<pb::Value>), String> {
        let t = self.session.as_ref().map(|s| s.t).unwrap_or(self.t);
        let need = self.compare.info().3;
        let value = |input: &Entity<InputState>| -> Result<pb::Value, String> {
            Ok(pb::Value {
                bytes: encode_value(&input.read(cx).value(), t, self.hex, false)?,
                u64: None,
            })
        };
        Ok((
            (need >= 1).then(|| value(&self.value)).transpose()?,
            (need >= 2).then(|| value(&self.value2)).transpose()?,
        ))
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        let Some(cdp) = target::connection(cx) else {
            return;
        };
        let (value, value_to) = match self.values(cx) {
            Ok(v) => v,
            Err(e) => {
                self.problem = Some(e);
                cx.notify();
                return;
            }
        };
        let first = self.session.is_none();
        let spaces = Self::spaces(cx);
        let Some(space) = spaces
            .iter()
            .find(|s| s.id == self.space)
            .or(spaces.iter().find(|s| s.id == target::main_memory_id(cx)))
            .or(spaces.first())
            .cloned()
        else {
            self.problem = Some("The emulator has no memory to scan.".into());
            cx.notify();
            return;
        };
        let (t, compare, hex, aligned) = (self.t, self.compare, self.hex, self.aligned);
        self.busy = Some(if first {
            "First Scan…".into()
        } else {
            "Next Scan…".into()
        });
        self.problem = None;
        cx.notify();
        let started = Instant::now();
        let run = target::generation(cx);
        let space_id = space.id.clone();
        let task = cdp::run(async move {
            let mut client = cdp.search_client();
            if first {
                client
                    .start(pb::StartSearchRequest {
                        ranges: vec![pb::AddressRange {
                            space: space.id.clone(),
                            address: 0,
                            length: space.size,
                        }],
                        r#type: t.wire() as i32,
                        comparison: compare.wire() as i32,
                        value,
                        value_to,
                        aligned: aligned && !t.is_pattern(),
                        big_endian: None,
                    })
                    .await
            } else {
                client
                    .next(pb::NextSearchRequest {
                        comparison: compare.wire() as i32,
                        value,
                        value_to,
                    })
                    .await
            }
        });
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = None;
                if target::generation(cx) != run {
                    // Another emulator runs now.
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Ok(r)) => {
                        let r = r.into_inner();
                        let secs = started.elapsed().as_secs_f32();
                        let space = this
                            .session
                            .as_ref()
                            .map(|s| s.space.clone())
                            .unwrap_or(space_id);
                        this.session = Some(Session {
                            run,
                            t: this.session.as_ref().map(|s| s.t).unwrap_or(t),
                            space,
                            hex,
                            results: r.results,
                            scans: r.scans,
                            message: format!(
                                "{} result{} · {secs:.1} s",
                                r.results,
                                if r.results == 1 { "" } else { "s" }
                            ),
                        });
                        // A next scan compares against what was found.
                        if first {
                            this.compare = Compare::Changed;
                        }
                        this.offset = 0;
                        this.page(0, cx);
                    }
                    Ok(Err(s)) => this.problem = Some(cdp::describe(&s)),
                    Err(e) => this.problem = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(cdp) = target::connection(cx) else {
            return;
        };
        let task =
            cdp::run(async move { cdp.search_client().undo(pb::UndoSearchRequest {}).await });
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(r)) => {
                        let r = r.into_inner();
                        if let Some(s) = &mut this.session {
                            s.results = r.results;
                            s.scans = r.scans;
                            s.message = format!("Back to {} results.", r.results);
                        }
                        this.offset = 0;
                        this.page(0, cx);
                    }
                    Ok(Err(s)) => this.problem = Some(cdp::describe(&s)),
                    Err(e) => this.problem = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        if let Some(cdp) = target::connection(cx) {
            cdp::spawn(async move {
                let _ = cdp.search_client().end(pb::EndSearchRequest {}).await;
            });
        }
        self.forget();
        cx.notify();
    }

    fn forget(&mut self) {
        self.session = None;
        self.rows.clear();
        self.pointers = None;
        self.offset = 0;
        self.compare = Compare::Equal;
    }

    /// The hex address of one to keep, as the type picked above.
    fn save_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.session.as_ref().map(|s| s.t).unwrap_or(self.t);
        let space = self
            .session
            .as_ref()
            .map(|s| s.space.clone())
            .or_else(|| {
                let spaces = Self::spaces(cx);
                let picked = spaces.iter().find(|s| s.id == self.space);
                picked.or(spaces.first()).map(|s| s.id.clone())
            })
            .unwrap_or_default();
        let weak = cx.entity().downgrade();
        quick_input::prompt(
            format!("Address to save as {} in {space} (hex)", t.label()),
            move |text, _, cx| match super::disassembly::parse_address(&text) {
                Some(address) => {
                    let saved = Saved::new(space.clone(), address, t, 16);
                    saved_addresses::add(saved, cx);
                }
                None => {
                    let _ = weak.update(cx, |this, cx| {
                        this.problem = Some(format!("'{text}' is not a hex address."));
                        cx.notify();
                    });
                }
            },
            window,
            cx,
        );
    }

    /// Asks for a saved address's new value.
    fn write_saved(&mut self, saved: &Saved, window: &mut Window, cx: &mut Context<Self>) {
        let be = Self::is_big_endian(&saved.space, cx);
        let (space, address, t, hex) = (saved.space.clone(), saved.address, saved.t, self.hex);
        let weak = cx.entity().downgrade();
        quick_input::prompt(
            format!("Write a {} at {address:08X}", t.label()),
            move |text, _, cx| match encode_value(&text, t, hex, be) {
                Ok(bytes) => saved_addresses::write(&space, address, bytes, cx),
                Err(e) => {
                    let _ = weak.update(cx, |this, cx| {
                        this.problem = Some(e);
                        cx.notify();
                    });
                }
            },
            window,
            cx,
        );
    }

    fn is_big_endian(space: &str, cx: &App) -> bool {
        target::description(cx)
            .is_some_and(|d| d.spaces.iter().any(|s| s.id == space && s.big_endian))
    }

    /// The addresses kept for this game: held, renamed, written, opened in Memory, copied as codes.
    fn saved(&self, console: &str, cx: &mut Context<Self>) -> gpui_kit::Div {
        let list = saved_addresses::list(cx).to_vec();
        let section = div().flex().flex_col().min_h_0().child(
            title_row(section_title("Saved Addresses"))
                .child(muted(format!("{}", list.len())))
                .child(div().flex_1())
                .child(
                    row_button(
                        "saved-copy-all".into(),
                        icons::COPY,
                        "Copy the list, to share it",
                    )
                    .when(list.is_empty(), |d| d.opacity(0.4))
                    .on_click(|_, _, cx| {
                        if !saved_addresses::list(cx).is_empty() {
                            let text = saved_addresses::to_text(cx);
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                    }),
                )
                .child(
                    row_button(
                        "saved-paste".into(),
                        icons::CLIPPY,
                        "Add a copied list to this one",
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        let text = cx.read_from_clipboard().and_then(|c| c.text());
                        let text = text.unwrap_or_default();
                        this.problem = saved_addresses::add_text(&text, cx).err();
                        cx.notify();
                    })),
                )
                .child(
                    tool(
                        "saved-add",
                        icons::ADD,
                        Some("Add Address".into()),
                        true,
                        false,
                    )
                    .on_click(cx.listener(|this, _, window, cx| this.save_address(window, cx))),
                ),
        );
        if list.is_empty() {
            return section.child(
                muted("Keep an address with + beside a result. Its value can be named, changed and frozen here.")
                    .px(px(12.))
                    .line_height(relative(1.5)),
            );
        }
        let mut rows = div()
            .id("saved-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .pb(px(8.));
        for (i, s) in list.into_iter().enumerate() {
            let be = Self::is_big_endian(&s.space, cx);
            let frozen = saved_addresses::is_frozen(&s, cx);
            let now = s
                .now
                .as_ref()
                .map_or("?".into(), |b| format_value(b, s.t, self.hex, be));
            let codes = s
                .now
                .as_ref()
                .and_then(|b| super::consoles::write_codes(console, &s.space, s.address, b))
                .unwrap_or_default()
                .join("\n");
            let [go, freeze, name, write, gone] = std::array::from_fn(|_| s.clone());
            let about = s.t.label();
            rows = rows.child(
                result_row()
                    .child(
                        div()
                            .id(SharedString::from(format!("saved-freeze-{i}")))
                            .cursor_pointer()
                            .child(page::check(frozen, false))
                            .tooltip(tip("Freeze: keep writing this value"))
                            .on_click(move |_, _, cx| {
                                saved_addresses::set_frozen(
                                    &freeze.space,
                                    freeze.address,
                                    !frozen,
                                    cx,
                                )
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("saved-name-{i}")))
                            .flex_1()
                            .min_w(px(60.))
                            .truncate()
                            .cursor_pointer()
                            .child(if s.name.is_empty() {
                                "Unnamed".to_owned()
                            } else {
                                s.name.clone()
                            })
                            .when(s.name.is_empty(), |d| {
                                d.text_color(theme::description_foreground())
                            })
                            .tooltip(tip("Rename"))
                            .on_click(move |_, window, cx| {
                                let (space, address) = (name.space.clone(), name.address);
                                quick_input::prompt_with(
                                    "Name of the address",
                                    name.name.clone(),
                                    move |text, _, cx| {
                                        saved_addresses::rename(&space, address, &text, cx)
                                    },
                                    window,
                                    cx,
                                )
                            }),
                    )
                    .child(address_link(format!("saved-go-{i}"), go.space, go.address))
                    .child(
                        div()
                            .id(SharedString::from(format!("saved-now-{i}")))
                            .w(px(100.))
                            .flex_none()
                            .truncate()
                            .font_family(theme::MONO_FONT)
                            .when(frozen, |d| d.text_color(theme::text_link()))
                            .child(now)
                            .tooltip(tip(about)),
                    )
                    .child(
                        row_button(
                            format!("saved-write-{i}"),
                            icons::EDIT,
                            "Write another value",
                        )
                        .on_click(cx.listener(
                            move |this, _, window, cx| this.write_saved(&write, window, cx),
                        )),
                    )
                    .child(
                        row_button(
                            format!("saved-code-{i}"),
                            icons::COPY,
                            "Copy as a cheat code",
                        )
                        .when(codes.is_empty(), |d| d.opacity(0.4))
                        .on_click(move |_, _, cx| {
                            if !codes.is_empty() {
                                cx.write_to_clipboard(ClipboardItem::new_string(codes.clone()))
                            }
                        }),
                    )
                    .child(
                        row_button(format!("saved-x-{i}"), icons::CLOSE, "Remove").on_click(
                            move |_, _, cx| saved_addresses::remove(&gone.space, gone.address, cx),
                        ),
                    ),
            );
        }
        section.child(rows)
    }

    fn write(&mut self, address: pb::Address, window: &mut Window, cx: &mut Context<Self>) {
        let t = self.session.as_ref().map(|s| s.t).unwrap_or(self.t);
        let hex = self.hex;
        let be = self.big_endian(cx);
        let weak = cx.entity().downgrade();
        quick_input::prompt(
            format!("Write a {} at {:08X}", t.label(), address.address),
            move |text, _, cx| {
                let bytes = match encode_value(&text, t, hex, be) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        let _ = weak.update(cx, |this, cx| {
                            this.problem = Some(e);
                            cx.notify();
                        });
                        return;
                    }
                };
                let request = pb::WriteMemoryRequest {
                    address: Some(address.clone()),
                    data: bytes,
                };
                let weak = weak.clone();
                super::memory_dump::write_memory(cx, request, move |cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.problem = None;
                        this.page(this.offset, cx)
                    });
                });
            },
            window,
            cx,
        );
    }

    fn find_pointers(&mut self, address: pb::Address, cx: &mut Context<Self>) {
        let Some(cdp) = target::connection(cx) else {
            return;
        };
        let at = address.address;
        self.pointers = Some((at, Ok(Vec::new())));
        cx.notify();
        let task = cdp::run(async move {
            cdp.search_client()
                .find_pointers(pb::FindPointersRequest {
                    target: Some(address),
                    ranges: Vec::new(),
                    max_depth: 3,
                    max_offset: 0x1000,
                    limit: 500,
                })
                .await
        });
        cx.spawn(async move |this, cx: &mut AsyncApp| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.pointers = Some((
                    at,
                    match result {
                        Ok(Ok(r)) => Ok(r
                            .into_inner()
                            .chains
                            .iter()
                            .map(|c| {
                                let base = c.base.as_ref().map(|a| a.address).unwrap_or(0);
                                let n = c.offsets.len();
                                let mut text = format!("[{base:08X}]");
                                for (i, o) in c.offsets.iter().enumerate() {
                                    if i + 1 < n {
                                        text.push_str(&format!(" → [+{o:X}]"));
                                    } else {
                                        text.push_str(&format!(" + {o:X}"));
                                    }
                                }
                                text
                            })
                            .collect()),
                        Ok(Err(s)) => Err(cdp::describe(&s)),
                        Err(e) => Err(e),
                    },
                ));
                cx.notify();
            });
        })
        .detach();
    }
}

/// The line over the results and over the saved addresses.
fn title_row(title: gpui_kit::Div) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(38.))
        .px(px(12.))
        .child(title)
}

fn result_row() -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.))
        .h(px(24.))
        .px(px(12.))
        .hover(|s| s.bg(theme::list_hover()))
}

/// An address that opens in Memory.
fn address_link(id: String, space: String, address: u64) -> impl IntoElement {
    div()
        .id(SharedString::from(id))
        .w(px(72.))
        .flex_none()
        .font_family(theme::MONO_FONT)
        .text_color(theme::text_link())
        .cursor_pointer()
        .child(format!("{address:08X}"))
        .tooltip(tip("Show in Memory"))
        .on_click(move |_, window, cx| super::memory::show(space.clone(), address, window, cx))
}

/// The three steps, the ones to do now standing out.
fn steps(first: bool) -> gpui_kit::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(8.))
        .children(STEPS.iter().enumerate().flat_map(|(i, text)| {
            let now = first == (i == 0);
            let done = !first && i == 0;
            [
                (i > 0).then(|| {
                    icon(icons::CHEVRON_RIGHT, px(14.))
                        .text_color(theme::description_foreground())
                        .into_any_element()
                }),
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .when(!now, |d| d.text_color(theme::description_foreground()))
                        .child(
                            div()
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_full()
                                .text_size(px(11.))
                                .border_1()
                                .border_color(if now {
                                    theme::button_bg()
                                } else {
                                    theme::input_border()
                                })
                                .when(now, |d| {
                                    d.bg(theme::button_bg()).text_color(theme::button_fg())
                                })
                                .map(|d| {
                                    if done {
                                        d.child(icon(icons::CHECK, px(12.)))
                                    } else {
                                        d.child((i + 1).to_string())
                                    }
                                }),
                        )
                        .child(*text)
                        .into_any_element(),
                ),
            ]
            .into_iter()
            .flatten()
        }))
}

impl Focusable for Scanner {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Scanner {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = target::is_connected(cx);
        let page = div()
            .id("scanner")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme::editor_bg());
        if !connected {
            return page
                .child(no_emulator::page(
                    "The Cheat Scanner finds a value in the game's memory. Start an emulator to scan it.",
                ))
                .into_any_element();
        }
        if !target::has_capability(cx, "search") {
            return page
                .child(page::empty(
                    icons::SEARCH,
                    "This emulator does not search memory (no Search service).",
                    None,
                ))
                .into_any_element();
        }
        let first = self.session.is_none();
        let t = self.session.as_ref().map(|s| s.t).unwrap_or(self.t);
        let compares: Vec<Compare> = COMPARES
            .iter()
            .filter(|c| if first { c.2 } else { c.3 })
            .filter(|c| !t.is_pattern() || c.0.fits_patterns())
            .map(|c| c.0)
            .collect();
        if !compares.contains(&self.compare) {
            self.compare = compares[0];
        }
        let need = self.compare.info().3;
        let spaces = Self::spaces(cx);
        let space_id = if spaces.iter().any(|s| s.id == self.space) {
            self.space.clone()
        } else {
            spaces
                .iter()
                .find(|s| s.id == target::main_memory_id(cx))
                .or(spaces.first())
                .map(|s| s.id.clone())
                .unwrap_or_default()
        };
        self.space = space_id.clone();
        let idle = self.busy.is_none();

        let weak = cx.entity().downgrade();
        let type_picker = page::picker("scan-type", t.label())
            .disabled(!first)
            .dropdown_menu(move |mut menu, _, _| {
                for (value, title) in TYPES {
                    let weak = weak.clone();
                    menu = menu.item(PopupMenuItem::new(title).checked(value == t).on_click(
                        move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.t = value;
                                cx.notify();
                            });
                        },
                    ));
                }
                menu
            });
        let weak = cx.entity().downgrade();
        let current = self.compare;
        let compare_picker =
            page::picker("scan-compare", current.info().0).dropdown_menu(move |mut menu, _, _| {
                for c in &compares {
                    let weak = weak.clone();
                    let c = *c;
                    menu = menu.item(
                        PopupMenuItem::new(c.info().0)
                            .checked(c == current)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.compare = c;
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let weak = cx.entity().downgrade();
        let space_label = spaces
            .iter()
            .find(|s| s.id == space_id)
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let space_picker = page::picker("scan-space", space_label)
            .disabled(!first)
            .dropdown_menu(move |mut menu, _, _| {
                for s in &spaces {
                    let weak = weak.clone();
                    let id = s.id.clone();
                    menu = menu.item(
                        PopupMenuItem::new(format!("{} · {} MB", s.name, (s.size >> 20).max(1)))
                            .checked(id == space_id)
                            .on_click(move |_, _, cx| {
                                let _ = weak.update(cx, |this, cx| {
                                    this.space = id.clone();
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            });
        let check = |id: &'static str, on: bool, label: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(5.))
                .cursor_pointer()
                .child(page::check(on, false))
                .child(label)
        };
        let form = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .flex_none()
            .p(px(12.))
            .border_b_1()
            .border_color(theme::widget_border())
            .child(steps(first))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(type_picker)
                    .child(compare_picker)
                    .when(need >= 1, |d| {
                        d.child(div().w(px(160.)).child(Input::new(&self.value).small()))
                    })
                    .when(need >= 2, |d| {
                        d.child(div().w(px(160.)).child(Input::new(&self.value2).small()))
                    })
                    .when(!t.is_pattern(), |d| {
                        d.child(check("scan-hex", self.hex, "Hex").on_click(cx.listener(
                            |this, _, _, cx| {
                                this.hex = !this.hex;
                                cx.notify();
                            },
                        )))
                    })
                    .when(first && !t.is_pattern(), |d| {
                        d.child(check("scan-aligned", self.aligned, "Aligned").on_click(
                            cx.listener(|this, _, _, cx| {
                                this.aligned = !this.aligned;
                                cx.notify();
                            }),
                        ))
                    })
                    .child(space_picker),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        tool(
                            "scan-run",
                            icons::SEARCH,
                            Some(if first {
                                "First Scan".into()
                            } else {
                                "Next Scan".into()
                            }),
                            idle,
                            true,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.scan(cx))),
                    )
                    .child(
                        tool(
                            "scan-undo",
                            icons::DISCARD,
                            Some("Undo Scan".into()),
                            idle && self.session.as_ref().is_some_and(|s| s.scans > 1),
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
                    )
                    .child(
                        tool(
                            "scan-new",
                            icons::NEW_FILE,
                            Some("New Scan".into()),
                            idle && !first,
                            false,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
                    )
                    .child(div().flex_1())
                    .when_some(self.busy.clone(), |d, b| d.child(muted(b)))
                    .when_some(
                        self.session
                            .as_ref()
                            .map(|s| format!("Scan {}: {}", s.scans, s.message)),
                        |d, m| d.child(muted(m)),
                    ),
            )
            .child(
                match self.problem.clone() {
                    Some(p) => problem(p),
                    None => muted(next_step(self.session.as_ref().map(|s| s.results))),
                }
                .line_height(relative(1.4)),
            );

        // ── Results ──
        let console = super::cheats::console_id(cx);
        let hex = self.session.as_ref().map(|s| s.hex).unwrap_or(self.hex);
        let head = result_row()
            .text_size(px(12.))
            .text_color(theme::description_foreground())
            .child(div().w(px(72.)).flex_none().child("Address"))
            .child(div().flex_1().child("Value"))
            .child(div().flex_1().child("Before"))
            .child(div().w(px(112.)).flex_none());
        let mut table = div()
            .id("scan-rows")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut codes_all: Vec<String> = Vec::new();
        for (i, r) in self.rows.iter().enumerate() {
            let address = r.address.clone().unwrap_or_default();
            let now = r
                .value
                .as_ref()
                .map(|v| format_value(&v.bytes, t, hex, false))
                .unwrap_or_else(|| "?".into());
            let before = r
                .previous
                .as_ref()
                .map(|v| format_value(&v.bytes, t, hex, false))
                .unwrap_or_default();
            let bytes = r
                .value
                .as_ref()
                .or(r.previous.as_ref())
                .map(|v| v.bytes.clone())
                .unwrap_or_default();
            let codes =
                super::consoles::write_codes(&console, &address.space, address.address, &bytes)
                    .unwrap_or_default();
            codes_all.extend(codes.iter().cloned());
            let changed = !before.is_empty() && before != now;
            let (go, wr, ptr) = (address.clone(), address.clone(), address.clone());
            let keep = Saved::new(
                address.space.clone(),
                address.address,
                t,
                bytes.len() as u64,
            );
            let copy = codes.join("\n");
            table = table.child(
                result_row()
                    .child(address_link(format!("scan-go-{i}"), go.space, go.address))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::MONO_FONT)
                            .when(changed, |d| d.text_color(rgb(0xe8a030)))
                            .child(now),
                    )
                    .child(
                        muted(before)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(theme::MONO_FONT),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .w(px(112.))
                            .justify_end()
                            .gap(px(4.))
                            .child(
                                row_button(
                                    format!("scan-write-{i}"),
                                    icons::EDIT,
                                    "Write another value",
                                )
                                .on_click(cx.listener(
                                    move |this, _, window, cx| this.write(wr.clone(), window, cx),
                                )),
                            )
                            .child(
                                row_button(
                                    format!("scan-save-{i}"),
                                    icons::ADD,
                                    "Keep in Saved Addresses",
                                )
                                .on_click(move |_, _, cx| saved_addresses::add(keep.clone(), cx)),
                            )
                            .child(
                                row_button(
                                    format!("scan-code-{i}"),
                                    icons::COPY,
                                    "Copy as a cheat code",
                                )
                                .when(copy.is_empty(), |d| d.opacity(0.4))
                                .on_click(move |_, _, cx| {
                                    if !copy.is_empty() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            copy.clone(),
                                        ))
                                    }
                                }),
                            )
                            .child(
                                row_button(
                                    format!("scan-ptr-{i}"),
                                    icons::REFERENCES,
                                    "Find pointers that lead here",
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| this.find_pointers(ptr.clone(), cx),
                                )),
                            ),
                    ),
            );
        }
        let total = self.session.as_ref().map(|s| s.results).unwrap_or(0);
        let offset = self.offset;
        let results = title_row(section_title("Results")).when(total > 0, |d| {
            d.child(muted(format!(
                "{}–{} of {total}",
                offset + 1,
                (offset + PAGE as u64).min(total)
            )))
            .child(
                tool("scan-prev", icons::CHEVRON_LEFT, None, offset > 0, false).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.offset = this.offset.saturating_sub(PAGE as u64);
                        this.page(this.offset, cx);
                    }),
                ),
            )
            .child(
                tool(
                    "scan-next",
                    icons::CHEVRON_RIGHT,
                    None,
                    offset + (PAGE as u64) < total,
                    false,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.offset += PAGE as u64;
                    this.page(this.offset, cx);
                })),
            )
            .child(div().flex_1())
            .child(
                tool(
                    "scan-codes",
                    icons::COPY,
                    Some("Copy Page as Codes".into()),
                    !codes_all.is_empty(),
                    false,
                )
                .on_click(move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(codes_all.join("\n")))
                }),
            )
        });
        let pointers = self.pointers.as_ref().map(|(at, chains)| {
            let mut d = div()
                .id("scan-pointers")
                .flex()
                .flex_col()
                .flex_none()
                .gap(px(3.))
                .max_h(px(200.))
                .overflow_y_scroll()
                .m(px(12.))
                .p(px(8.))
                .rounded(px(4.))
                .border_1()
                .border_color(theme::widget_border())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(section_title(format!("Pointers to {at:08X}")))
                        .child(div().flex_1())
                        .child(
                            tool("scan-ptr-close", icons::CLOSE, None, true, false).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.pointers = None;
                                    cx.notify();
                                }),
                            ),
                        ),
                );
            match chains {
                Ok(c) if c.is_empty() => {
                    d = d.child(muted("Looking… (no chains of up to 3 pointers yet)"))
                }
                Ok(c) => {
                    for line in c.iter().take(200) {
                        d = d.child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(12.))
                                .child(line.clone()),
                        );
                    }
                }
                Err(e) => d = d.child(problem(e.clone())),
            }
            d
        });
        let narrow = self.width.get() < NARROW;
        let scanned = self.session.is_some();
        let results = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(results)
            .map(|d| {
                if scanned {
                    d.child(head).child(table)
                } else {
                    d.child(muted("The addresses a scan finds are listed here.").px(px(12.)))
                }
            })
            .children(pointers);
        let saved = self
            .saved(&console, cx)
            .border_color(theme::widget_border())
            .when(narrow, |d| d.flex_none().h(relative(0.4)).border_t_1())
            .when(!narrow, |d| d.w(relative(0.5)).flex_none().border_l_1());
        page.flex()
            .flex_col()
            .child(page::measure(&self.width, NARROW))
            .child(form)
            .child(
                div()
                    .flex()
                    .when(narrow, |d| d.flex_col())
                    .flex_1()
                    .min_h_0()
                    .child(results)
                    .child(saved),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_comes_next() {
        assert!(next_step(None).contains("First Scan"));
        assert!(next_step(Some(0)).contains("Undo Scan"));
        assert!(next_step(Some(1)).starts_with("One address is left"));
        assert!(next_step(Some(10)).starts_with("10 addresses are left"));
        assert!(next_step(Some(11)).contains("Next Scan"));
    }

    #[test]
    fn encodes_and_formats_values() {
        assert_eq!(
            encode_value("1000", ScanType::U32, false, false).unwrap(),
            1000u32.to_le_bytes()
        );
        assert_eq!(
            encode_value("3E8", ScanType::U32, true, false).unwrap(),
            1000u32.to_le_bytes()
        );
        assert_eq!(
            encode_value("-1", ScanType::I16, false, false).unwrap(),
            [0xff, 0xff]
        );
        assert_eq!(
            encode_value("-1", ScanType::U8, false, false).unwrap(),
            [0xff]
        );
        assert!(encode_value("256", ScanType::U8, false, false).is_err());
        assert!(encode_value("128", ScanType::I8, false, false).is_err());
        assert_eq!(
            encode_value("1.5", ScanType::F32, false, false).unwrap(),
            1.5f32.to_le_bytes()
        );
        assert_eq!(
            encode_value("DE AD", ScanType::Bytes, false, false).unwrap(),
            [0xde, 0xad]
        );
        assert_eq!(
            encode_value("1", ScanType::U16, false, true).unwrap(),
            [0, 1]
        );
        assert_eq!(
            format_value(&[0xff, 0xff], ScanType::I16, false, false),
            "-1"
        );
        assert_eq!(
            format_value(&1000u32.to_le_bytes(), ScanType::U32, true, false),
            "0x000003E8"
        );
        assert_eq!(format_value(b"AB\x01", ScanType::Text, false, false), "AB·");
    }
}
