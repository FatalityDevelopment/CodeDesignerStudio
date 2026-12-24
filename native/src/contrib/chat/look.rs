//! How the chat looks: Code Designer's Disassembly colours (its toolbar and panels, Consolas for code, yellow
//! mnemonics, teal labels, blue addresses, the gold of the current line) on a layout like Claude's: a spinner and a
//! shimmering status while Claude works, quiet one-line tool calls, MCP calls picked out by server, and thumbnails.

use std::time::Duration;

use gpui_kit::{Rgba, rgb, rgba};
use serde_json::Value;

/// Code Designer's colours, as the Disassembly editor uses them: the code colours (Settings › Code Colors) for
/// what stands for code, and the Disassembly's own for the rest.
pub mod colour {
    use super::*;
    use crate::platform::code_colors::current as code;

    /// Instructions that act (`.cd-op` of a branch): tool and command names.
    pub fn mnemonic() -> Rgba {
        code().branch
    }
    /// Labels (`.cd-label`): MCP servers and agents.
    pub fn label() -> Rgba {
        code().label
    }
    /// Addresses (`.cd-addr`): paths and numbers.
    pub fn address() -> Rgba {
        code().address
    }
    /// Branch targets: what a call works on.
    pub fn target() -> Rgba {
        code().number
    }
    /// Strings in arguments.
    pub fn string() -> Rgba {
        code().string
    }
    /// Argument names, as argument registers are coloured.
    pub fn argument() -> Rgba {
        code().argument
    }
    /// The current line's gold: what is running now.
    pub fn current() -> Rgba {
        rgb(0xf0c040)
    }
    pub fn done() -> Rgba {
        rgb(0x89d185)
    }
    pub fn error() -> Rgba {
        rgb(0xf48771)
    }
    /// Claude's own orange, for its spinner.
    pub fn claude() -> Rgba {
        rgb(0xd97757)
    }
    /// The toolbar's background (`.cd-toolbar`).
    pub fn toolbar() -> Rgba {
        rgb(0x252526)
    }
    /// Panel borders.
    pub fn border() -> Rgba {
        rgb(0x3e3e42)
    }
    /// Raised panels (the search bar's).
    pub fn panel() -> Rgba {
        rgba(0xffffff0a)
    }
    /// The current line's background, faint: a running call's row.
    pub fn running_bg() -> Rgba {
        rgba(0xf0c04012)
    }
}

/// Claude's spinner: a star that grows and shrinks.
// No ✳ (U+2733): Windows draws it as a green emoji. ✱ takes its place.
const SPINNER: [&str; 10] = ["·", "✢", "✱", "✶", "✻", "✽", "✻", "✶", "✱", "✢"];

pub fn spinner_frame(elapsed: Duration) -> &'static str {
    SPINNER[(elapsed.as_millis() / 120) as usize % SPINNER.len()]
}

/// What the status says while Claude works, a new word every few seconds, in Code Designer's trade.
const VERBS: [&str; 14] = [
    "Thinking",
    "Disassembling",
    "Tracing",
    "Decoding",
    "Stepping",
    "Patching",
    "Hooking",
    "Scanning",
    "Dumping",
    "Unpacking",
    "Probing",
    "Mapping",
    "Assembling",
    "Reasoning",
];

pub fn verb(elapsed: Duration, seed: usize) -> &'static str {
    VERBS[(elapsed.as_secs() as usize / 4 + seed) % VERBS.len()]
}

/// Each character's colour for the status's shimmer: a bright band sweeping left to right over `base`.
pub fn shimmer(text: &str, elapsed: Duration, base: Rgba, bright: Rgba) -> Vec<(char, Rgba)> {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len() as f32;
    // The band crosses the text and a little beyond every 1.6 s.
    let phase = (elapsed.as_millis() % 1600) as f32 / 1600.;
    let centre = phase * (n + 8.) - 4.;
    chars
        .into_iter()
        .enumerate()
        .map(|(i, c)| {
            let d = (i as f32 - centre).abs();
            let t = (1. - d / 3.).clamp(0., 1.);
            (c, mix(base, bright, t))
        })
        .collect()
}

fn mix(a: Rgba, b: Rgba, t: f32) -> Rgba {
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// "12s", "1m 05s".
pub fn elapsed_text(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {:02}s", s / 60, s % 60)
    }
}

/// A model as Claude's own apps name it: `claude-opus-5-5` → Opus 5.5. None for an id of another shape.
pub fn model_name(id: &str) -> Option<String> {
    let id = id.split('[').next()?.strip_prefix("claude-")?;
    // A date at the end is the model's build.
    let parts: Vec<&str> = id
        .split('-')
        .filter(|p| p.len() != 8 || !p.bytes().all(|b| b.is_ascii_digit()))
        .collect();
    let is_number = |p: &&&str| p.bytes().all(|b| b.is_ascii_digit());
    let version: Vec<&str> = parts.iter().filter(is_number).copied().collect();
    let family = parts.iter().find(|p| !is_number(p))?;
    if version.len() + 1 != parts.len() {
        return None;
    }
    let mut letters = family.chars();
    let first = letters.next()?.to_uppercase();
    let name = format!("{first}{}", letters.as_str());
    Some(if version.is_empty() {
        name
    } else {
        format!("{name} {}", version.join("."))
    })
}

/// "Good morning", by the hour of the day.
pub fn greeting(hour: i64) -> &'static str {
    match hour {
        5..12 => "Good morning",
        12..18 => "Good afternoon",
        _ => "Good evening",
    }
}

/// An MCP tool's server and tool (`mcp__ps2__read_memory` → ps2, read_memory).
pub fn mcp_parts(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("mcp__")?;
    let (server, tool) = rest.split_once("__")?;
    (!server.is_empty() && !tool.is_empty()).then_some((server, tool))
}

/// A server's badge colour: the same server always gets the same one.
pub fn server_colour(server: &str) -> Rgba {
    const PALETTE: [u32; 6] = [0x4ec9b0, 0x4fc1ff, 0xd7ba7d, 0xc586c0, 0x89d185, 0xce9178];
    let h = server
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    rgb(PALETTE[h as usize % PALETTE.len()])
}

/// A call's arguments on one line, coloured as operands are: `address=0x00100000 length=64 space="ee"`.
pub fn argument_tokens(input: &Value, max_chars: usize) -> Vec<(String, Rgba)> {
    let Some(map) = input.as_object() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut used = 0;
    for (k, v) in map {
        if used >= max_chars {
            out.push(("…".into(), rgb(0x808080)));
            break;
        }
        let (text, colour) = match v {
            Value::String(s) => {
                // One line, whatever the text: a script's lines run on.
                let short: String = s
                    .chars()
                    .take(40)
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .collect();
                let more = if s.chars().count() > 40 { "…" } else { "" };
                (format!("\"{short}{more}\""), colour::string())
            }
            Value::Number(n) => (n.to_string(), colour::address()),
            Value::Bool(b) => (b.to_string(), colour::address()),
            Value::Null => ("null".into(), colour::address()),
            Value::Array(a) => (format!("[{}]", a.len()), rgb(0xb4b4b4)),
            Value::Object(_) => ("{…}".into(), rgb(0xb4b4b4)),
        };
        used += k.len() + text.len() + 2;
        if !out.is_empty() {
            out.push((" ".into(), rgb(0x808080)));
        }
        out.push((format!("{k}="), colour::argument()));
        out.push((text, colour));
    }
    out
}

/// The tasks of a TodoWrite call: (text, status), the text in progress as its active form.
pub fn todos(input: &Value) -> Vec<(String, String)> {
    input
        .get("todos")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| {
            let status = t
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("pending")
                .to_owned();
            let content = t.get("content").and_then(Value::as_str).unwrap_or_default();
            let active = t
                .get("activeForm")
                .and_then(Value::as_str)
                .filter(|a| !a.is_empty() && status == "in_progress");
            (active.unwrap_or(content).to_owned(), status)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names_models_as_claude_does() {
        let name = |id| model_name(id);
        assert_eq!(name("claude-opus-4-5").as_deref(), Some("Opus 4.5"));
        assert_eq!(
            name("claude-sonnet-4-20250514").as_deref(),
            Some("Sonnet 4")
        );
        assert_eq!(
            name("claude-3-5-haiku-20241022").as_deref(),
            Some("Haiku 3.5")
        );
        assert_eq!(name("claude-sonnet-4-5[1m]").as_deref(), Some("Sonnet 4.5"));
        assert_eq!(name("Default"), None);
    }

    #[test]
    fn splits_mcp_tool_names() {
        assert_eq!(
            mcp_parts("mcp__ps2__read_memory"),
            Some(("ps2", "read_memory"))
        );
        assert_eq!(
            mcp_parts("mcp__studio__ui_click"),
            Some(("studio", "ui_click"))
        );
        assert_eq!(mcp_parts("Read"), None);
        assert_eq!(mcp_parts("mcp__x"), None);
        assert_eq!(server_colour("ps2"), server_colour("ps2"));
    }

    #[test]
    fn colours_arguments_as_operands() {
        let t = argument_tokens(&json!({"address": 4096, "space": "ee"}), 80);
        let text: String = t.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(text, "address=4096 space=\"ee\"");
        assert_eq!(t[1].1, colour::address());
        assert_eq!(t[4].1, colour::string());
        let script = argument_tokens(&json!({"source": "nop\njr ra"}), 80);
        assert_eq!(script[1].0, "\"nop jr ra\"");
    }

    #[test]
    fn shimmer_lights_a_band_that_moves() {
        let base = rgb(0x808080);
        let bright = rgb(0xffffff);
        let a = shimmer("Disassembling", Duration::from_millis(400), base, bright);
        let b = shimmer("Disassembling", Duration::from_millis(1000), base, bright);
        let brightest = |v: &[(char, Rgba)]| {
            v.iter()
                .enumerate()
                .max_by(|x, y| x.1.1.r.total_cmp(&y.1.1.r))
                .map(|x| x.0)
                .unwrap()
        };
        assert!(brightest(&b) > brightest(&a));
        assert_eq!(spinner_frame(Duration::ZERO), "·");
        assert_eq!(elapsed_text(Duration::from_secs(65)), "1m 05s");
    }

    #[test]
    fn shows_the_task_in_progress_by_its_active_form() {
        let t = todos(&json!({"todos":[
            {"content":"Find the pad","status":"completed","activeForm":"Finding the pad"},
            {"content":"Build Joker","status":"in_progress","activeForm":"Building Joker"}]}));
        assert_eq!(t[0].0, "Find the pad");
        assert_eq!(t[1], ("Building Joker".into(), "in_progress".into()));
    }
}
