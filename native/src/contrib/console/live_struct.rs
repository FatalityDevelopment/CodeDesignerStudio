//! A game object's fields with their values as the game runs: the `struct_show` tool Claude shows a layout with, and
//! the reading the chat's struct card does while it is on screen.

use std::{
    cell::RefCell,
    collections::HashMap,
    fmt::Write as _,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{App, AsyncApp};
use serde_json::{Value, json};

use super::{ai_code::spawn_tool, ai_labels::code_space, memory_edits::Source, patches, target};
use crate::platform::ai_tools::{self, AiTool, Done, Risk, address, arg, object, string};

/// The most bytes from the first field to the last.
const MOST: u64 = 0x10000;
const EVERY: Duration = Duration::from_millis(400);
/// How often the windows are drawn again to see whether the card still is, and when it counts as gone.
const LOOK: Duration = Duration::from_secs(2);
const GONE: Duration = Duration::from_secs(5);
/// How long a changed value stands out.
const FRESH: Duration = Duration::from_millis(1500);

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub offset: u64,
    pub name: String,
    pub kind: Kind,
    pub comment: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Unsigned(u8),
    Signed(u8),
    Float,
    Double,
    Pointer,
    Flag,
    Text(u16),
    Bytes(u16),
}

impl Kind {
    /// "u8", "s16", "float", "ptr", "flag", "text[16]", "bytes[12]", and C's names for them.
    pub fn parse(text: &str) -> Option<Self> {
        let t = text.trim().to_ascii_lowercase();
        if let Some((kind, n)) = t.strip_suffix(']').and_then(|t| t.split_once('[')) {
            let n = n.trim();
            let n: u16 = match n.strip_prefix("0x") {
                Some(hex) => u16::from_str_radix(hex, 16).ok()?,
                None => n.parse().ok()?,
            };
            return match kind.trim() {
                _ if n == 0 || n > 1024 => None,
                "text" | "char" | "string" => Some(Self::Text(n)),
                "bytes" | "byte" | "u8" => Some(Self::Bytes(n)),
                _ => None,
            };
        }
        Some(match t.as_str() {
            "u8" | "byte" | "uint8_t" => Self::Unsigned(1),
            "u16" | "uint16_t" => Self::Unsigned(2),
            "u32" | "uint32_t" => Self::Unsigned(4),
            "u64" | "uint64_t" => Self::Unsigned(8),
            "s8" | "i8" | "int8_t" => Self::Signed(1),
            "s16" | "i16" | "short" | "int16_t" => Self::Signed(2),
            "s32" | "i32" | "int" | "int32_t" => Self::Signed(4),
            "s64" | "i64" | "int64_t" => Self::Signed(8),
            "u128" => Self::Bytes(16),
            "float" | "f32" => Self::Float,
            "double" | "f64" => Self::Double,
            "ptr" | "pointer" | "void*" => Self::Pointer,
            "flag" | "bool" => Self::Flag,
            _ => return None,
        })
    }

    pub fn size(self) -> u64 {
        match self {
            Self::Unsigned(n) | Self::Signed(n) => n.into(),
            Self::Float | Self::Pointer => 4,
            Self::Double => 8,
            Self::Flag => 1,
            Self::Text(n) | Self::Bytes(n) => n.into(),
        }
    }

    pub fn name(self) -> String {
        match self {
            Self::Unsigned(n) => format!("u{}", n * 8),
            Self::Signed(n) => format!("s{}", n * 8),
            Self::Float => "float".into(),
            Self::Double => "double".into(),
            Self::Pointer => "ptr".into(),
            Self::Flag => "flag".into(),
            Self::Text(n) => format!("text[{n}]"),
            Self::Bytes(n) => format!("bytes[{n}]"),
        }
    }

    pub fn value(self, bytes: &[u8], big_endian: bool) -> String {
        let number = || {
            bytes.iter().enumerate().fold(0u64, |v, (i, b)| {
                let place = if big_endian { bytes.len() - 1 - i } else { i };
                v | u64::from(*b) << (8 * place)
            })
        };
        match self {
            Self::Unsigned(_) => number().to_string(),
            Self::Signed(n) => {
                let unused = 64 - 8 * u32::from(n);
                (((number() << unused) as i64) >> unused).to_string()
            }
            Self::Float => short(f32::from_bits(number() as u32).to_string(), number()),
            Self::Double => short(f64::from_bits(number()).to_string(), number()),
            Self::Pointer => format!("{:08X}", number()),
            Self::Flag => match bytes[0] {
                0 => "off".into(),
                1 => "on".into(),
                n => n.to_string(),
            },
            Self::Text(_) => {
                let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
                let text = bytes[..end].iter().map(|b| super::memory::ascii(*b));
                format!("\"{}\"", text.collect::<String>())
            }
            Self::Bytes(_) => patches::hex_of(&bytes[..bytes.len().min(16)]),
        }
    }
}

/// A float with too many digits to be one is shown as its bits.
fn short(text: String, bits: u64) -> String {
    if text.len() <= 14 {
        text
    } else {
        format!("{bits:08X}")
    }
}

/// The fields of a `struct_show` call.
pub fn fields(input: &Value) -> Result<Vec<Field>, String> {
    let list = input
        .get("fields")
        .and_then(Value::as_array)
        .filter(|l| !l.is_empty())
        .ok_or("Pass fields.")?;
    let mut out = Vec::new();
    for f in list {
        let offset = address(f, "offset")?;
        let name = arg(f, "name").unwrap_or_else(|| format!("field_{offset:X}"));
        let kind = arg(f, "type").ok_or_else(|| format!("{name} has no type."))?;
        let kind = Kind::parse(&kind).ok_or_else(|| {
            format!("{name}: no type {kind}; use u8 to u64, s8 to s64, float, double, ptr, flag, text[n] or bytes[n].")
        })?;
        if offset + kind.size() > MOST {
            return Err(format!("{name} is past the first {MOST:X} (hex) bytes."));
        }
        out.push(Field {
            offset,
            name,
            kind,
            comment: arg(f, "comment").unwrap_or_default(),
        });
    }
    out.sort_by_key(|f| f.offset);
    Ok(out)
}

/// The bytes the fields span, from the object's start.
pub fn span(fields: &[Field]) -> u64 {
    fields
        .iter()
        .map(|f| f.offset + f.kind.size())
        .max()
        .unwrap_or(0)
}

pub fn register(cx: &mut App) {
    ai_tools::register(
        cx,
        AiTool::new(
            "struct_show",
            Risk::Read,
            "Shows the user a game object as a table of its fields with their values, kept current while the game runs, and answers the values now. Use it once you know a layout (from tool_struct_find, or from reading the code that uses it), with the names you worked out.",
            object(
                json!({
                    "name": string("What the object is: Player."),
                    "address": string("Where it starts, hex."),
                    "space": string("The memory space (default the console's code space)."),
                    "fields": { "type": "array", "description": "Its fields.", "items": object(json!({
                        "offset": string("From the start, hex."),
                        "name": string("What it is called."),
                        "type": string("u8, u16, u32, u64, s8, s16, s32, s64, float, double, ptr, flag, text[n] or bytes[n]."),
                        "comment": string("What it is for, briefly."),
                    }), &["offset", "name", "type"]) },
                }),
                &["name", "address", "fields"],
            ),
            |args, cx, done: Done| {
                let prepared = (|| {
                    let at = address(&args, "address")?;
                    let fields = fields(&args)?;
                    let space = arg(&args, "space").unwrap_or_else(|| code_space(cx));
                    let source = Source::of(&space, cx).ok_or("No game is running.")?;
                    Ok::<_, String>((at, fields, space, source))
                })();
                let (at, fields, space, source) = match prepared {
                    Ok(p) => p,
                    Err(e) => return done(Err(e), cx),
                };
                let name = arg(&args, "name").unwrap_or_else(|| "Object".into());
                let game = patches::game(cx).unwrap_or_default();
                let big_endian = big_endian(&space, cx);
                spawn_tool(cx, done, async move |cx| {
                    let r = source.read(&space, at, span(&fields), cx).await?;
                    if !r.unreadable.is_empty() || (r.data.len() as u64) < span(&fields) {
                        return Err(format!("Not all of {at:08X} can be read in {space}."));
                    }
                    let mut out = format!("{name} at {at:08X} in {space} of {game}\n");
                    for f in &fields {
                        let from = f.offset as usize;
                        let bytes = &r.data[from..from + f.kind.size() as usize];
                        let _ = writeln!(
                            out,
                            "  +{:04X} {} {} = {}",
                            f.offset,
                            f.kind.name(),
                            f.name,
                            f.kind.value(bytes, big_endian)
                        );
                    }
                    Ok(out)
                });
            },
        ),
    );
}

pub fn big_endian(space: &str, cx: &App) -> bool {
    target::description(cx)
        .and_then(|d| d.spaces.iter().find(|s| s.id == space))
        .is_some_and(|s| s.big_endian)
}

// ── Following it while it is shown ──────────────────────────────────────────

type Watched = (String, u64, u64);

struct Live {
    data: Rc<Vec<u8>>,
    /// When each byte last changed.
    changed: Vec<Option<Instant>>,
    drawn: Instant,
}

thread_local! {
    static LIVE: RefCell<HashMap<Watched, Live>> = RefCell::default();
}

/// What a card shows of its object now.
pub struct Now {
    data: Rc<Vec<u8>>,
    fresh: Vec<bool>,
}

impl Now {
    /// A field's value, and whether it just changed; None while it is not read.
    pub fn value(&self, f: &Field, big_endian: bool) -> Option<(String, bool)> {
        let range = f.offset as usize..(f.offset + f.kind.size()) as usize;
        let bytes = self.data.get(range.clone())?;
        let fresh = self.fresh[range].iter().any(|f| *f);
        Some((f.kind.value(bytes, big_endian), fresh))
    }
}

/// The memory there, read again and again for as long as something draws it; None without a game.
pub fn watch(space: &str, at: u64, length: u64, cx: &App) -> Option<Now> {
    if length == 0 || length > MOST || !target::is_connected(cx) {
        return None;
    }
    let key: Watched = (space.to_owned(), at, length);
    let now = Instant::now();
    LIVE.with_borrow_mut(|all| match all.get_mut(&key) {
        Some(live) => {
            live.drawn = now;
            let fresh = |t: &Option<Instant>| t.is_some_and(|t| t.elapsed() < FRESH);
            Some(Now {
                data: live.data.clone(),
                fresh: live.changed.iter().map(fresh).collect(),
            })
        }
        None => {
            all.insert(
                key.clone(),
                Live {
                    data: Rc::default(),
                    changed: vec![None; length as usize],
                    drawn: now,
                },
            );
            cx.spawn(async move |cx: &mut AsyncApp| follow(key, cx).await)
                .detach();
            None
        }
    })
}

async fn follow(key: Watched, cx: &mut AsyncApp) {
    let (space, at, length) = &key;
    let generation = cx.update(|cx| target::generation(cx));
    let mut looked = Instant::now();
    loop {
        let source = cx.update(|cx| {
            (target::is_connected(cx) && target::generation(cx) == generation)
                .then(|| Source::of(space, cx))
                .flatten()
        });
        let gone = LIVE.with_borrow(|l| l.get(&key).is_none_or(|l| l.drawn.elapsed() > GONE));
        let Some(source) = source.filter(|_| !gone) else {
            break;
        };
        let read = source.read(space, *at, *length, cx).await;
        let changed = match read {
            Ok(r) if r.unreadable.is_empty() && r.data.len() as u64 == *length => {
                LIVE.with_borrow_mut(|all| all.get_mut(&key).is_some_and(|l| l.take(r.data)))
            }
            _ => false,
        };
        if changed || looked.elapsed() > LOOK {
            looked = Instant::now();
            cx.update(|cx| cx.refresh_windows());
        }
        cx.background_executor().timer(EVERY).await;
    }
    LIVE.with_borrow_mut(|l| l.remove(&key));
}

impl Live {
    /// Takes what was read; whether it is news.
    fn take(&mut self, data: Vec<u8>) -> bool {
        if *self.data == data {
            return false;
        }
        let now = Instant::now();
        for (i, (old, new)) in self.data.iter().zip(&data).enumerate() {
            if old != new {
                self.changed[i] = Some(now);
            }
        }
        self.data = Rc::new(data);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_values_by_their_type() {
        let v = |kind: &str, bytes: &[u8]| Kind::parse(kind).unwrap().value(bytes, false);
        assert_eq!(v("s16", &[0xfe, 0xff]), "-2");
        assert_eq!(v("s64", &[0xff; 8]), "-1");
        assert_eq!(v("float", &1.5f32.to_le_bytes()), "1.5");
        assert_eq!(v("ptr", &[0, 0x5a, 0x34, 0]), "00345A00");
        assert_eq!(v("char[4]", b"ab\0c"), "\"ab\"");
        assert_eq!(Kind::Unsigned(2).value(&[1, 2], true), "258");
        assert_eq!(Kind::parse("text[0]"), None);
        assert_eq!(Kind::parse("vector"), None);
    }

    #[test]
    fn reads_the_fields_a_call_gives() {
        let input = json!({"fields": [
            {"offset": "10", "name": "health", "type": "u32"},
            {"offset": "0x0", "name": "x", "type": "float", "comment": "east"},
        ]});
        let f = fields(&input).unwrap();
        assert_eq!((f[0].name.as_str(), f[1].offset), ("x", 0x10));
        assert_eq!(span(&f), 0x14);
        assert!(fields(&json!({"fields": [{"offset": "0", "name": "a", "type": "vec"}]})).is_err());
        assert!(
            fields(&json!({"fields": [{"offset": "10000", "name": "a", "type": "u8"}]})).is_err()
        );
    }

    #[test]
    fn marks_what_changed() {
        let mut live = Live {
            data: Rc::default(),
            changed: vec![None; 2],
            drawn: Instant::now(),
        };
        // The first read changes nothing: there was nothing to compare with.
        assert!(live.take(vec![1, 2]) && live.changed == [None, None]);
        assert!(!live.take(vec![1, 2]));
        assert!(live.take(vec![1, 3]));
        assert!(live.changed[0].is_none() && live.changed[1].is_some());
    }
}
