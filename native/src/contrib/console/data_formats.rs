//! Data formats (Code Designer's DataFormat overrides): stretches of code space the Disassembly shows as data
//! rather than instructions (a table of words, floats, text), per game. Set from the Disassembly's context menu or
//! by Claude (data_format_*). Kept in storage as `dataFormats.<serial>`.

use std::fmt::Write as _;

use gpui_kit::App;
use serde_json::{Value, json};

use super::{ai_labels::code_space, cdp::pb, cheats};
use crate::{
    base::storage,
    platform::ai_tools::{self, AiTool, Risk, address, arg, count, need, object, string},
};

pub const FORMATS: [&str; 5] = ["byte", "half", "word", "float", "text"];

#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    pub space: String,
    pub start: u64,
    pub length: u64,
    pub format: String,
}

fn key(cx: &App) -> String {
    format!("dataFormats.{}", cheats::game_key(cx))
}

pub fn list(cx: &App) -> Vec<Range> {
    storage::get(&key(cx))
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|v| {
            Some(Range {
                space: v.get("space")?.as_str()?.to_owned(),
                start: v.get("start")?.as_u64()?,
                length: v.get("length")?.as_u64()?,
                format: v.get("format")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

fn save(cx: &mut App, ranges: &[Range]) {
    let list: Vec<Value> = ranges
        .iter()
        .map(|r| json!({ "space": r.space, "start": r.start, "length": r.length, "format": r.format }))
        .collect();
    storage::set(&key(cx), Value::Array(list));
    cx.refresh_windows();
}

/// Cuts `[start, start + length)` out of the ranges of a space.
fn cut(ranges: Vec<Range>, space: &str, start: u64, length: u64) -> Vec<Range> {
    let end = start + length;
    let mut out = Vec::new();
    for r in ranges {
        let r_end = r.start + r.length;
        if r.space != space || r_end <= start || r.start >= end {
            out.push(r);
            continue;
        }
        if r.start < start {
            out.push(Range {
                length: start - r.start,
                ..r.clone()
            });
        }
        if r_end > end {
            out.push(Range {
                start: end,
                length: r_end - end,
                ..r
            });
        }
    }
    out
}

/// Shows a stretch as `format` ("code" clears it).
pub fn set(cx: &mut App, space: &str, start: u64, length: u64, format: &str) -> Result<(), String> {
    if format != "code" && !FORMATS.contains(&format) {
        return Err(format!(
            "{format} is not one of {}, or code.",
            FORMATS.join(", ")
        ));
    }
    let mut ranges = cut(list(cx), space, start, length);
    if format != "code" {
        ranges.push(Range {
            space: space.to_owned(),
            start,
            length,
            format: format.to_owned(),
        });
    }
    ranges.sort_by_key(|r| (r.space.clone(), r.start));
    save(cx, &ranges);
    Ok(())
}

/// The data a row's bytes are, as an assembler directive: (mnemonic, operands).
pub fn data_text(format: &str, bytes: &[u8], big_endian: bool) -> (String, String) {
    let word = |b: &[u8]| -> u32 {
        let mut a = [0u8; 4];
        a[..b.len().min(4)].copy_from_slice(&b[..b.len().min(4)]);
        if big_endian {
            u32::from_be_bytes(a)
        } else {
            u32::from_le_bytes(a)
        }
    };
    match format {
        "byte" => (
            ".byte".into(),
            bytes
                .iter()
                .map(|b| format!("0x{b:02x}"))
                .collect::<Vec<_>>()
                .join(", "),
        ),
        "half" => (
            ".half".into(),
            bytes
                .chunks(2)
                .map(|c| {
                    let h = if c.len() < 2 {
                        u16::from(c[0])
                    } else if big_endian {
                        u16::from_be_bytes([c[0], c[1]])
                    } else {
                        u16::from_le_bytes([c[0], c[1]])
                    };
                    format!("0x{h:04x}")
                })
                .collect::<Vec<_>>()
                .join(", "),
        ),
        "float" => (".float".into(), format!("{}", f32::from_bits(word(bytes)))),
        "text" => {
            let mut s = String::from("\"");
            for &b in bytes {
                match b {
                    0x20..=0x7e if b != b'"' && b != b'\\' => s.push(b as char),
                    0 => s.push_str("\\0"),
                    _ => {
                        let _ = write!(s, "\\x{b:02x}");
                    }
                }
            }
            s.push('"');
            (".ascii".into(), s)
        }
        _ => (".word".into(), format!("0x{:08x}", word(bytes))),
    }
}

/// Rows of a space as the data formats show them: those in a range become data, with no target or flow.
pub fn apply(
    cx: &App,
    space: &str,
    big_endian: bool,
    rows: Vec<pb::Instruction>,
) -> Vec<pb::Instruction> {
    let ranges: Vec<Range> = list(cx).into_iter().filter(|r| r.space == space).collect();
    if ranges.is_empty() {
        return rows;
    }
    rows.into_iter()
        .map(|mut i| {
            if let Some(r) = ranges
                .iter()
                .find(|r| i.address >= r.start && i.address < r.start + r.length)
            {
                let (m, o) = data_text(&r.format, &i.bytes, big_endian);
                i.text = format!("{m} {o}");
                i.mnemonic = m;
                i.operands = o;
                i.target = None;
                i.flow = pb::InstructionFlow::Normal as i32;
                i.hint.clear();
            }
            i
        })
        .collect()
}

pub fn register(cx: &mut App) {
    ai_tools::register(
        cx,
        AiTool::sync(
            "data_format_set",
            Risk::Write,
            "Shows a stretch of the game's code space in Disassembly as data instead of instructions: byte, half, word, float or text (code puts instructions back). For tables, strings and floats the disassembler would read as nonsense.",
            object(
                json!({
                    "address": string("Where it starts, hex."),
                    "length": string("How many bytes, hex."),
                    "format": { "type": "string", "enum": ["byte", "half", "word", "float", "text", "code"], "description": "How to show it." },
                    "space": string("The memory space (default the console's code space)."),
                }),
                &["address", "length", "format"],
            ),
            |args, cx| {
                let start = address(args, "address")?;
                let length = address(args, "length")?.max(1);
                let format = need(args, "format")?.to_lowercase();
                let space = arg(args, "space").unwrap_or_else(|| code_space(cx));
                set(cx, &space, start, length, &format)?;
                Ok(format!(
                    "{start:08X}-{:08X} shows as {format}.",
                    start + length - 1
                ))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "data_format_list",
            Risk::Read,
            "The stretches of the game's code space Disassembly shows as data (data_format_set).",
            object(
                json!({ "limit": ai_tools::number("At most this many (default 200).") }),
                &[],
            ),
            |args, cx| {
                let all = list(cx);
                if all.is_empty() {
                    return Ok("Everything shows as code.".into());
                }
                let mut out = String::new();
                for r in all.iter().take(count(args, "limit", 200) as usize) {
                    let _ = writeln!(
                        out,
                        "{} {:08X}-{:08X} {}",
                        r.space,
                        r.start,
                        r.start + r.length - 1,
                        r.format
                    );
                }
                Ok(out)
            },
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_ranges_and_writes_data() {
        let r = |start, length| Range {
            space: "ee".into(),
            start,
            length,
            format: "word".into(),
        };
        let left = cut(vec![r(0x100, 0x40)], "ee", 0x110, 0x10);
        assert_eq!(left, vec![r(0x100, 0x10), r(0x120, 0x20)]);
        assert_eq!(
            cut(vec![r(0x100, 0x10)], "iop", 0x100, 0x10),
            vec![r(0x100, 0x10)]
        );
        assert_eq!(
            data_text("word", &[0x78, 0x56, 0x34, 0x12], false).1,
            "0x12345678"
        );
        assert_eq!(
            data_text("float", &0x3f80_0000u32.to_le_bytes(), false).1,
            "1"
        );
        assert_eq!(data_text("text", b"Hi\0\x01", false).1, "\"Hi\\0\\x01\"");
        assert_eq!(data_text("half", &[1, 0, 2, 0], false).1, "0x0001, 0x0002");
    }
}
