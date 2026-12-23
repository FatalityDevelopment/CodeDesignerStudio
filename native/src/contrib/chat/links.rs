//! Links in Claude's replies: an address opens the Disassembly there, a file opens in the editor at its line, and
//! only a web address goes to the browser. Addresses Claude writes (`0x00123450`, or `00123450` as code) are made
//! links before the reply is drawn.

use std::{borrow::Cow, path::PathBuf};

use gpui_kit::{App, Window};

use super::suggest;
use crate::platform::{ai_tools::parse_hex, notifications};

const CODE: &str = "studio:code/";
const MEMORY: &str = "studio:memory/";

#[derive(Debug, PartialEq)]
pub enum Target {
    Web,
    Code(u64),
    Memory(u64),
    /// A file, and its line (from 1) when the link names one.
    File(String, Option<u32>),
    /// A scheme nothing here opens.
    Unknown,
}

pub fn parse(url: &str) -> Target {
    let lower = url.to_ascii_lowercase();
    if ["http://", "https://", "mailto:"]
        .iter()
        .any(|s| lower.starts_with(s))
    {
        return Target::Web;
    }
    if let Some(a) = url.strip_prefix(CODE) {
        return parse_hex(a).map_or(Target::Unknown, Target::Code);
    }
    if let Some(a) = url.strip_prefix(MEMORY) {
        return parse_hex(a).map_or(Target::Unknown, Target::Memory);
    }
    let path = match lower.strip_prefix("file://") {
        // file:///F:/x is F:/x; file:///home/x is /home/x.
        Some(_) => {
            let rest = &url["file://".len()..];
            match rest.strip_prefix('/') {
                Some(p) if p.as_bytes().get(1) == Some(&b':') => p,
                _ => rest,
            }
        }
        None => url,
    };
    let path = decode(path);
    // `src/a.rs#L12`, `src/a.rs:12`, `src/a.rs:12:5`.
    let number = |t: &str| t.parse::<u32>().ok().filter(|n| *n > 0);
    if let Some((p, line)) = path.rsplit_once("#L") {
        let digits: String = line.chars().take_while(char::is_ascii_digit).collect();
        return Target::File(p.to_owned(), number(&digits));
    }
    let mut path = path.as_str();
    let mut line = None;
    while let Some((p, n)) = path.rsplit_once(':')
        && let Some(n) = number(n)
        && !p.is_empty()
    {
        line = Some(n);
        path = p;
    }
    // `C:\x` is a drive; any other scheme is not a file's.
    match path.find(':') {
        Some(i) if i != 1 => Target::Unknown,
        _ if path.is_empty() || path.starts_with('#') => Target::Unknown,
        _ => Target::File(path.to_owned(), line),
    }
}

/// %20 and the like in a link's path.
fn decode(text: &str) -> String {
    let b = text.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let byte = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(byte.unwrap_or(b[i]));
        i += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// Opens Disassembly at an address, on the console's first CPU.
pub fn show_code(address: u64, window: &mut Window, cx: &mut App) {
    match crate::contrib::console::default_cpu(cx) {
        Some(cpu) => crate::contrib::console::show_disassembly(&cpu, address, window, cx),
        None => notifications::info(cx, "Start a game or open a dump to see this address."),
    }
}

/// Opens Memory at an address, in the console's main space.
pub fn show_memory(address: u64, window: &mut Window, cx: &mut App) {
    match crate::contrib::console::default_space(cx) {
        Some(space) => crate::contrib::console::show_memory(space, address, window, cx),
        None => notifications::info(cx, "Start a game or open a dump to see this address."),
    }
}

/// Opens what a link in a reply names. `folder` is the one the chat works in.
pub fn open(url: &str, folder: Option<PathBuf>, window: &mut Window, cx: &mut App) {
    match parse(url) {
        Target::Web => cx.open_url(url),
        Target::Code(address) => show_code(address, window, cx),
        Target::Memory(address) => show_memory(address, window, cx),
        Target::File(path, line) => {
            let full = folder.unwrap_or_default().join(&path);
            if !full.is_file() {
                return notifications::info(cx, format!("There is no file {path}."));
            }
            match line {
                Some(n) => crate::contrib::files::open_at(&full, n - 1, 0, false, window, cx),
                None => crate::contrib::files::open_file(&full, false, window, cx),
            }
        }
        Target::Unknown => notifications::info(cx, format!("Studio cannot open {url}.")),
    }
}

/// An address written as code: `0x` and at least 6 digits, or 8 digits from 0 (a commit's or a date's digits are not
/// one), alone between its marks.
fn code_address(text: &str) -> Option<u64> {
    let digits = text.strip_prefix("0x").or_else(|| text.strip_prefix('$'));
    let known = match digits {
        Some(d) => (6..=8).contains(&d.len()),
        None => text.len() == 8 && text.starts_with('0'),
    };
    (known
        && digits
            .unwrap_or(text)
            .bytes()
            .all(|b| b.is_ascii_hexdigit()))
    .then(|| parse_hex(text))
    .flatten()
}

/// A reply with its addresses made links, outside code blocks and links it has already.
pub fn with_addresses(text: &str) -> Cow<'_, str> {
    if !text.contains("0x") && !text.contains('`') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len() + 64);
    let mut fence: Option<String> = None;
    let mut changed = false;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let first = t.chars().next().filter(|c| matches!(c, '`' | '~'));
        let mark: String = t.chars().take_while(|c| Some(*c) == first).collect();
        match &fence {
            Some(open) => {
                if mark.starts_with(open.as_str()) && t.trim_end() == mark {
                    fence = None;
                }
                out.push_str(line);
            }
            None if mark.len() >= 3 => {
                fence = Some(mark);
                out.push_str(line);
            }
            // Code by its indentation.
            None if line.starts_with("    ") || line.starts_with('\t') => out.push_str(line),
            None => changed |= link_line(line, &mut out),
        }
    }
    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(text)
    }
}

/// One line of prose with its addresses made links; whether it had any.
fn link_line(line: &str, out: &mut String) -> bool {
    let bare = suggest::addresses(line);
    let mut changed = false;
    let mut at = 0;
    let mut i = 0;
    // How deep in [ ] and whether in the ( ) after it.
    let (mut label, mut url) = (0usize, false);
    let b = line.as_bytes();
    while i < b.len() {
        match b[i] {
            b'`' => {
                let ticks = b[i..].iter().take_while(|c| **c == b'`').count();
                let mark = &line[i..i + ticks];
                let Some(end) = line[i + ticks..].find(mark).map(|e| i + ticks + e) else {
                    i += ticks;
                    continue;
                };
                let code = &line[i + ticks..end];
                let end = end + ticks;
                if label == 0
                    && !url
                    && let Some(address) = code_address(code)
                {
                    out.push_str(&line[at..i]);
                    out.push_str(&format!("[{}]({CODE}{address:08X})", &line[i..end]));
                    at = end;
                    changed = true;
                }
                i = end;
                continue;
            }
            b'[' => label += 1,
            b']' => {
                label = label.saturating_sub(1);
                url = b.get(i + 1) == Some(&b'(');
            }
            b')' => url = false,
            _ => {}
        }
        if label == 0
            && !url
            && let Some(&(a, end)) = bare.iter().find(|f| f.0 == i)
            && (a == 0 || matches!(b[a - 1], b' ' | b'(' | b'*' | b'\t'))
            && let Some(address) =
                code_address(&line[a..end]).filter(|_| line[a..].starts_with("0x"))
        {
            out.push_str(&line[at..a]);
            out.push_str(&format!("[{}]({CODE}{address:08X})", &line[a..end]));
            at = end;
            i = end;
            changed = true;
            continue;
        }
        i += 1;
    }
    out.push_str(&line[at..]);
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tells_what_a_link_opens() {
        assert_eq!(parse("https://example.com/a:1"), Target::Web);
        assert_eq!(parse("studio:code/00123450"), Target::Code(0x12_3450));
        assert_eq!(parse("studio:memory/0x100"), Target::Memory(0x100));
        let file = |p: &str, l| Target::File(p.into(), l);
        assert_eq!(parse("src/a.rs"), file("src/a.rs", None));
        assert_eq!(parse("src/a.rs:12"), file("src/a.rs", Some(12)));
        assert_eq!(parse("src/a.rs:12:5"), file("src/a.rs", Some(12)));
        assert_eq!(parse("src/a.rs#L7-L9"), file("src/a.rs", Some(7)));
        assert_eq!(
            parse("F:\\my%20game\\a.cds:3"),
            file("F:\\my game\\a.cds", Some(3))
        );
        assert_eq!(parse("file:///F:/a.cds"), file("F:/a.cds", None));
        assert_eq!(parse("file:///home/a.cds"), file("/home/a.cds", None));
        // Nothing but a web address may reach the system's opener.
        for url in ["javascript:x", "ms-settings:x", "vscode://file/x", "#top"] {
            assert_eq!(parse(url), Target::Unknown, "{url}");
        }
    }

    #[test]
    fn links_the_addresses_of_a_reply() {
        assert_eq!(
            with_addresses("Jump is at 0x00123450 and `00123454`."),
            "Jump is at [0x00123450](studio:code/00123450) and [`00123454`](studio:code/00123454)."
        );
        assert_eq!(
            with_addresses("(0x123450)"),
            "([0x123450](studio:code/00123450))"
        );
        for same in [
            "`lui a0, 0x00100000`",
            "[0x00123450](studio:memory/00123450)",
            "[see `00123450`](a.rs)",
            "```mips\n0x00123450\n```\n",
            "commit `a1b2c3d4`, 20240115 and 0x10",
            "a `lone tick 0x",
            "https://x.y/0x00123450",
        ] {
            assert_eq!(with_addresses(same), same);
        }
        // Text around an address keeps its characters whatever they are.
        assert_eq!(
            with_addresses("é → 0x00123450 ← é"),
            "é → [0x00123450](studio:code/00123450) ← é"
        );
    }
}
