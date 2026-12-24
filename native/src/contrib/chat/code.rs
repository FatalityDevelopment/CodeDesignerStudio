//! Code in the chat as the rest of Code Designer colours it. A fenced block in Code Designer's own languages (`cds`,
//! `mips`, `arm`, `x86`, `asm`) takes the shared code colours (Settings › Code Colors), as a `.cds` file in the
//! editor and the Disassembly do: `a0` is the same colour in a reply as in a listing. Any other language goes to the
//! editor's tree-sitter highlighter, in the editor's highlight theme.
//!
//! What tools answer is coloured by its lines: listings (`00100000  lw v0, 0(a0) ; name`), hex dumps, raw codes and
//! register values, in a tool's result, a card or a fenced block, their addresses links to the Disassembly.

use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    rc::Rc,
    sync::Arc,
};

use gpui_kit::{
    App, HighlightStyle, Rgba,
    base::text::CodeBlock,
    component::{
        Theme,
        highlighter::{HighlightTheme, SyntaxHighlighter},
        input::Rope,
    },
};

use super::suggest;
use crate::{
    contrib::console,
    platform::code_colors::{self, Palette, Token},
};

/// What a text view calls to colour a code block.
pub type Highlighter = Arc<dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync>;

/// Coloured stretches of a text, in order.
pub type Runs = Vec<(Range<usize>, HighlightStyle)>;

/// The fence names of texts that are in no language: as they are, a tool's answer, a file as Read gives it.
pub const PLAIN: &str = "studio-plain";
const OUTPUT: &str = "studio-output";
const NUMBERED: &str = "studio-numbered-";

/// The fence name that has the highlighter colour a block so.
pub fn fence_language(how: &As) -> String {
    match how {
        As::Output => OUTPUT.into(),
        As::Lang(lang) => lang.clone(),
        As::Numbered(lang) => format!("{NUMBERED}{lang}"),
    }
}

fn coloured(spans: Vec<(Range<usize>, Rgba)>) -> Runs {
    spans
        .into_iter()
        .map(|(range, colour)| {
            let style = HighlightStyle {
                color: Some(colour.into()),
                ..Default::default()
            };
            (range, style)
        })
        .collect()
}

/// The styles of `code` in the language `lang`: Code Designer's languages in `palette`, the rest in `theme`.
pub fn styles(lang: &str, code: &str, palette: &Palette, theme: &HighlightTheme) -> Runs {
    if lang == PLAIN {
        return Vec::new();
    }
    if let Some(lang) = lang.strip_prefix(NUMBERED) {
        return numbered(lang, code, palette, theme);
    }
    if lang == OUTPUT {
        return coloured(output_spans(code, palette));
    }
    if matches!(
        lang.to_ascii_lowercase().as_str(),
        "listing"
            | "disassembly"
            | "disasm"
            | "hexdump"
            | "hex"
            | "memory"
            | "registers"
            | "regs"
            | "codes"
            | "pnach"
    ) {
        return coloured(output_spans(code, palette));
    }
    if let Some(tokens) = console::fence_tokens(lang, code) {
        // Assembly with its addresses in front is a listing.
        if is_listing(code) {
            return coloured(output_spans(code, palette));
        }
        let spans = tokens.into_iter().map(|(r, t)| (r, palette.get(t)));
        return coloured(spans.collect());
    }
    // Making a language's highlighter compiles its queries, which takes many times what colouring a block does, and a
    // block is coloured again with every word Claude adds to it.
    thread_local! {
        static MADE: RefCell<HashMap<String, SyntaxHighlighter>> = RefCell::default();
    }
    MADE.with(|made| {
        let mut made = made.borrow_mut();
        if !made.contains_key(lang) {
            made.insert(lang.to_owned(), SyntaxHighlighter::new(lang));
        }
        let highlighter = made.get_mut(lang).expect("made above");
        highlighter.update(None, &Rope::from_str(code), None);
        highlighter.styles(&(0..code.len()), theme)
    })
}

/// The highlighter for the code colours and the editor's theme now. The same one is handed out while neither
/// changes, because a text view keeps a block's colours only while its highlighter is the same; a changed colour
/// gives a new one, and every block is coloured again.
pub fn highlighter(cx: &App) -> Highlighter {
    type Shared = Option<(Palette, Arc<HighlightTheme>, Highlighter)>;
    thread_local! {
        static SHARED: RefCell<Shared> = const { RefCell::new(None) };
    }
    let theme = Theme::global(cx).highlight_theme.clone();
    let palette = code_colors::current();
    SHARED.with(|shared| {
        let mut shared = shared.borrow_mut();
        if let Some((p, t, h)) = shared.as_ref()
            && *p == palette
            && Arc::ptr_eq(t, &theme)
        {
            return h.clone();
        }
        let for_blocks = theme.clone();
        let h: Highlighter = Arc::new(move |block: &CodeBlock| match block.lang() {
            Some(lang) => styles(&lang, &block.code(), &palette, &for_blocks),
            None if is_listing(&block.code()) || is_hex_dump(&block.code()) => {
                coloured(output_spans(&block.code(), &palette))
            }
            None => Vec::new(),
        });
        *shared = Some((palette, theme, h.clone()));
        h
    })
}

// ── What tools answer ───────────────────────────────────────────────────────

fn is_hex(text: &str, len: usize) -> bool {
    text.len() == len && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The words of a line from `at`, as byte ranges.
fn words(line: &str, at: usize) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut i = at;
    std::iter::from_fn(move || {
        let start = i + line[i..].find(|c: char| !c.is_whitespace())?;
        let end = line[start..]
            .find(char::is_whitespace)
            .map_or(line.len(), |n| start + n);
        i = end;
        Some(start..end)
    })
}

/// A line that starts with an address: the address, and where what it holds starts.
fn addressed(line: &str) -> Option<(Range<usize>, usize)> {
    let start = line.len() - line.trim_start().len();
    let (a, b) = *suggest::addresses(line).first().filter(|f| f.0 == start)?;
    let after = b + usize::from(line[b..].starts_with(':'));
    line[after..]
        .starts_with(char::is_whitespace)
        .then_some((a..b, after))
}

/// Where a hex dump line's bytes are (`00100000  27 BD FF F0 ...`), and where its text column starts.
fn hex_groups(line: &str, at: usize) -> Option<(Vec<Range<usize>>, usize)> {
    let mut groups: Vec<Range<usize>> = Vec::new();
    for w in words(line, at) {
        let word = &line[w.clone()];
        let size = groups.first().map_or(word.len(), |g| g.len());
        if !matches!(size, 2 | 4 | 8) || !is_hex(word, size) || groups.len() == 32 / size * 2 {
            break;
        }
        groups.push(w);
    }
    let least = match groups.first()?.len() {
        2 => 4,
        _ => 2,
    };
    let end = groups.last()?.end;
    (groups.len() >= least).then_some((groups, end))
}

/// Where a listing line's instruction starts, after its address and, when shown, the word it is encoded in.
fn instruction(line: &str, at: usize) -> Option<usize> {
    let mut words = words(line, at);
    let first = words.next()?;
    if is_hex(&line[first.clone()], 8) {
        return words.next().map(|w| w.start);
    }
    Some(first.start)
}

/// Whether a line is an address and an instruction one of the consoles has.
fn is_listing_line(line: &str) -> bool {
    let Some(start) = addressed(line).and_then(|(_, at)| instruction(line, at)) else {
        return false;
    };
    let code = &line[start..];
    ["mips", "arm", "x86"].iter().any(|lang| {
        console::fence_tokens(lang, code).is_some_and(|t| {
            t.first()
                .is_some_and(|(r, t)| r.start == 0 && matches!(t, Token::Mnemonic | Token::Branch))
        })
    })
}

/// Whether a text is mostly a disassembly listing.
pub fn is_listing(text: &str) -> bool {
    let (mut code, mut all) = (0, 0);
    for line in text.lines().filter(|l| !l.trim().is_empty()).take(40) {
        all += 1;
        code += usize::from(is_listing_line(line));
    }
    code > 0 && code * 2 >= all
}

/// Whether a text is mostly a hex dump.
pub fn is_hex_dump(text: &str) -> bool {
    let (mut dump, mut all) = (0, 0);
    for line in text.lines().filter(|l| !l.trim().is_empty()).take(40) {
        all += 1;
        dump += usize::from(addressed(line).is_some_and(|(_, at)| hex_groups(line, at).is_some()));
    }
    dump > 0 && dump * 2 >= all
}

/// The first address a text's lines start with.
pub fn first_address(text: &str) -> Option<u64> {
    let (line, at) = text
        .lines()
        .find_map(|l| addressed(l).map(|(at, _)| (l, at)))?;
    crate::platform::ai_tools::parse_hex(&line[at])
}

/// The colours of what a tool answered, line by line.
fn output_spans(text: &str, palette: &Palette) -> Vec<(Range<usize>, Rgba)> {
    let listing = is_listing(text);
    let assembly = match console::assembly_of(text) {
        "arm" => "nds",
        "x86" => "xbox",
        _ => "ps2",
    };
    let mut out = Vec::new();
    let mut offset = 0;
    for full in text.split_inclusive('\n') {
        let line = full.trim_end_matches(['\n', '\r']);
        line_spans(line, listing, assembly, palette, &mut |r, colour| {
            out.push((offset + r.start..offset + r.end, colour))
        });
        offset += full.len();
    }
    out
}

fn line_spans(
    line: &str,
    listing: bool,
    assembly: &str,
    palette: &Palette,
    push: &mut dyn FnMut(Range<usize>, Rgba),
) {
    if let Some((address, at)) = addressed(line) {
        if let Some((groups, end)) = hex_groups(line, at) {
            push(address, palette.address);
            for g in groups {
                // Zeros are quiet, so what is there stands out.
                let zero = line[g.clone()].bytes().all(|b| b == b'0');
                push(
                    g,
                    if zero {
                        palette.punctuation
                    } else {
                        palette.number
                    },
                );
            }
            let text = end + (line[end..].len() - line[end..].trim_start().len());
            if text < line.len() {
                push(text..line.len(), palette.string);
            }
            return;
        }
        let rest = line[at..].trim();
        if is_hex(rest, 8) || is_hex(rest, 4) {
            // A raw code, or a word in memory.
            let start = at + line[at..].find(rest).unwrap_or(0);
            push(address, palette.address);
            push(start..start + rest.len(), palette.number);
            return;
        }
        if let Some(start) = instruction(line, at).filter(|_| listing) {
            push(address, palette.address);
            let word = words(line, at).next().filter(|w| w.start < start);
            if let Some(w) = word {
                push(w, palette.punctuation);
            }
            // The operands go through the Disassembly's own colouring.
            let (code, comment) = match line[start..].find(" ;") {
                Some(i) => (start..start + i, start + i + 1),
                None => (start..line.len(), line.len()),
            };
            let op = words(&line[..code.end], start)
                .next()
                .unwrap_or(start..start);
            let branch = code_colors::is_branch(&line[op.clone()], assembly);
            push(
                op.clone(),
                if branch {
                    palette.branch
                } else {
                    palette.mnemonic
                },
            );
            let mut at = op.end;
            for (word, colour, _) in console::operand_tokens(&line[op.end..code.end]) {
                push(at..at + word.len(), colour);
                at += word.len();
            }
            if comment < line.len() {
                push(comment..line.len(), palette.comment);
            }
            return;
        }
    }
    let trimmed = line.trim();
    if listing
        && let Some(name) = trimmed.strip_suffix(':')
        && !name.is_empty()
        && !name.contains(char::is_whitespace)
    {
        let start = line.len() - line.trim_start().len();
        push(start..start + trimmed.len(), palette.label);
        return;
    }
    // Registers with their values (`a0 = 00100000`, `v0: 0x5`), and any address.
    let mut found: Vec<(Range<usize>, Rgba)> = suggest::addresses(line)
        .into_iter()
        .map(|(a, b)| (a..b, palette.address))
        .collect();
    for w in words(line, 0) {
        let word = line[w.clone()].trim_end_matches([':', '=']);
        let after = line[w.start + word.len()..].trim_start();
        if word.len() >= 2
            && let Some(value) = after.strip_prefix(['=', ':']).map(str::trim_start)
            && value
                .split(|c: char| !c.is_ascii_alphanumeric())
                .next()
                .is_some_and(|v| {
                    v.starts_with(|c: char| c.is_ascii_digit()) || is_hex(v, 8) || is_hex(v, 16)
                })
            && let Some(colour) = palette.register(word)
        {
            found.push((w.start..w.start + word.len(), colour));
        }
    }
    found.sort_by_key(|f| f.0.start);
    let mut end = 0;
    for (r, colour) in found {
        if r.start >= end {
            end = r.end;
            push(r, colour);
        }
    }
}

/// How a text is coloured.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum As {
    /// What a tool answered: by its lines.
    Output,
    /// A language, by its fence name.
    Lang(String),
    /// A file as Read gives it, each line after its number.
    Numbered(String),
}

/// The addresses in what a tool answered.
pub fn links(text: &str) -> Vec<(Range<usize>, u64)> {
    suggest::addresses(text)
        .into_iter()
        .filter_map(|(a, b)| {
            let address = crate::platform::ai_tools::parse_hex(&text[a..b])?;
            Some((a..b, address))
        })
        .collect()
}

/// A line of a file Read gave: how long its number and the mark after it are.
fn number_len(line: &str) -> Option<usize> {
    let digits = line.len() - line.trim_start().len();
    let end = digits + line[digits..].find(|c: char| !c.is_ascii_digit())?;
    let mark = line[end..]
        .chars()
        .next()
        .filter(|c| *c == '\u{2192}' || *c == '\t')?;
    (end > digits).then_some(end + mark.len_utf8())
}

/// A numbered file's colours: its numbers quiet, the rest in its language.
fn numbered(lang: &str, text: &str, palette: &Palette, theme: &HighlightTheme) -> Runs {
    let mut code = String::with_capacity(text.len());
    // Where each line is in the text and in the code, and its length with its end.
    let mut lines: Vec<(usize, usize, usize)> = Vec::new();
    let mut quiet = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let n = number_len(line).unwrap_or(0);
        quiet.push((at..at + n, palette.punctuation));
        lines.push((at + n, code.len(), line.len() - n));
        code.push_str(&line[n..]);
        at += line.len();
    }
    let mut out = coloured(quiet);
    let mut line = 0;
    for (r, style) in styles(lang, &code, palette, theme) {
        while line + 1 < lines.len() && lines[line].1 + lines[line].2 <= r.start {
            line += 1;
        }
        // A stretch over several lines goes around their numbers.
        for (shown, start, len) in lines[line..].iter().take_while(|l| l.1 < r.end) {
            let (a, b) = (r.start.max(*start), r.end.min(start + len));
            if a < b {
                out.push((shown + a - start..shown + b - start, style));
            }
        }
    }
    out.retain(|(r, _)| !r.is_empty());
    out.sort_by_key(|(r, _)| r.start);
    out
}

/// A text's colours now, kept while neither it nor the colours change: a chat is drawn many times a second while
/// Claude works.
pub fn shown(text: &str, how: &As, cx: &App) -> Rc<Runs> {
    type Kept = (Palette, Arc<HighlightTheme>, HashMap<u64, Rc<Runs>>);
    const MOST: usize = 256;
    thread_local! {
        static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) };
    }
    let theme = Theme::global(cx).highlight_theme.clone();
    let palette = code_colors::current();
    let mut hasher = DefaultHasher::new();
    (text, how).hash(&mut hasher);
    let key = hasher.finish();
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        if !kept.as_ref().is_some_and(|(p, t, m)| {
            *p == palette && Arc::ptr_eq(t, &theme) && (m.len() < MOST || m.contains_key(&key))
        }) {
            *kept = None;
        }
        let map = &mut kept
            .get_or_insert_with(|| (palette, theme.clone(), HashMap::new()))
            .2;
        map.entry(key)
            .or_insert_with(|| {
                Rc::new(match how {
                    As::Output => coloured(output_spans(text, &palette)),
                    As::Lang(lang) => styles(lang, text, &palette, &theme),
                    As::Numbered(lang) => numbered(lang, text, &palette, &theme),
                })
            })
            .clone()
    })
}

/// The fence name of a file's language, Code Designer's own first.
pub fn language_of(path: &str) -> &'static str {
    let ext = path.rsplit('.').next().unwrap_or_default();
    match ext.to_ascii_lowercase().as_str() {
        "cds" => "cds",
        "s" | "asm" => "asm",
        "pnach" => "pnach",
        _ => crate::contrib::files::language_for(Some(std::path::Path::new(path))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::code_colors::{Role, Token};

    #[test]
    fn colours_code_designer_and_assembly_as_the_disassembly_does() {
        let theme = HighlightTheme::default_dark();
        let palette = Palette::default_colours();
        let code = "address $00100000\nlui a0, $0010 // pad\nbeq v0, zero, :loop\n";
        let cds = styles("cds", code, &palette, &theme);
        let at = |text: &str| {
            let start = code.find(text).unwrap();
            cds.iter()
                .find(|(r, _)| r.start == start)
                .and_then(|(_, s)| s.color)
        };
        let colour = |t: Token| Some(palette.get(t).into());
        assert_eq!(at("address"), colour(Token::Keyword));
        assert_eq!(at("lui"), colour(Token::Mnemonic));
        assert_eq!(at("beq"), colour(Token::Branch));
        assert_eq!(at("a0"), colour(Token::Register(Role::Argument)));
        assert_eq!(at("v0"), colour(Token::Register(Role::Return)));
        assert_eq!(at("$0010"), colour(Token::Number));
        assert_eq!(at("// pad"), colour(Token::Comment));
        // The same register is the colour the Disassembly gives it.
        assert_eq!(at("a0"), palette.register("a0").map(Into::into));
        // Languages that are not Code Designer's go to the editor's own highlighter.
        assert!(!styles("rust", "fn main() {}", &palette, &theme).is_empty());
        assert!(
            styles("no-such-language", "x", &palette, &theme)
                .iter()
                .all(|(_, s)| *s == HighlightStyle::default())
        );
    }

    #[test]
    fn a_block_is_coloured_alike_whatever_came_before_it() {
        let palette = Palette::default_colours();
        let theme = HighlightTheme::default_dark();
        let texts = [
            "fn main() {}",
            "fn main() {\n    let a = \"b\";",
            "// all\nstruct B(u8);",
            "",
            "fn main() {}",
        ];
        for text in texts {
            let mut fresh = SyntaxHighlighter::new("rust");
            fresh.update(None, &Rope::from_str(text), None);
            assert_eq!(
                styles("rust", text, &palette, &theme),
                fresh.styles(&(0..text.len()), &*theme),
                "{text}"
            );
        }
    }

    fn colour_at(text: &str, spans: &[(Range<usize>, Rgba)], word: &str) -> Option<Rgba> {
        let start = text.find(word).unwrap();
        spans.iter().find(|(r, _)| r.start == start).map(|s| s.1)
    }

    #[test]
    fn colours_a_listing_as_the_disassembly() {
        let p = Palette::default_colours();
        let text = "FNC_Jump:\n  00100000  lui a0, $0010                        \n  00100004  jal $00123450                        ; sceCdRead\n  00100008  vadd.xyz vf1, vf2, vf3\n  0010000C  8C820000  lw v0, 0(a0)\n";
        assert!(is_listing(text) && !is_hex_dump(text));
        assert_eq!(first_address(text), Some(0x0010_0000));
        let spans = output_spans(text, &p);
        let at = |w| colour_at(text, &spans, w);
        assert_eq!(at("FNC_Jump:"), Some(p.label));
        assert_eq!(at("00100000"), Some(p.address));
        assert_eq!(at("lui"), Some(p.mnemonic));
        assert_eq!(at("a0"), Some(p.argument));
        assert_eq!(at("jal"), Some(p.branch));
        assert_eq!(at("; sceCdRead"), Some(p.comment));
        assert_eq!(at("vadd.xyz"), Some(p.mnemonic));
        assert_eq!(at("8C820000"), Some(p.punctuation));
        assert_eq!(at("v0"), Some(p.return_));
        assert_eq!(at(", $0010"), Some(p.punctuation));
        assert_eq!(at("vf1"), Some(p.special));
        // Runs are in order and do not overlap, as the text element needs them.
        assert!(spans.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        // ARM's `#` is a number there, not a comment.
        let arm = "02000100  ldr r0, [r1, #4]\n02000104  bne $02000100";
        let spans = output_spans(arm, &p);
        assert_eq!(colour_at(arm, &spans, "r0"), Some(p.argument));
        assert_eq!(colour_at(arm, &spans, "4]"), Some(p.number));
        // Prose with an address in it is no listing.
        assert!(!is_listing("Labelled 00100000 FNC_Jump in user."));
    }

    #[test]
    fn colours_memory_codes_and_registers() {
        let p = Palette::default_colours();
        let dump = "00100000  27 BD FF F0 00 00 00 41  '......A\n00100008: 27BDFFF0 00000000";
        assert!(is_hex_dump(dump) && !is_listing(dump));
        let spans = output_spans(dump, &p);
        assert_eq!(colour_at(dump, &spans, "27 BD"), Some(p.number));
        assert_eq!(colour_at(dump, &spans, "00 00"), Some(p.punctuation));
        assert_eq!(colour_at(dump, &spans, "'...."), Some(p.string));
        assert_eq!(colour_at(dump, &spans, "00100008"), Some(p.address));
        let codes = "20123456 000003E8";
        assert!(!is_hex_dump(codes));
        let spans = output_spans(codes, &p);
        assert_eq!(colour_at(codes, &spans, "20123456"), Some(p.address));
        assert_eq!(colour_at(codes, &spans, "000003E8"), Some(p.number));
        let regs = "a0 = 00100000  v0: 0x5  note: 5";
        let spans = output_spans(regs, &p);
        assert_eq!(colour_at(regs, &spans, "a0"), Some(p.argument));
        assert_eq!(colour_at(regs, &spans, "v0"), Some(p.return_));
        assert_eq!(colour_at(regs, &spans, "note"), None);
    }

    #[test]
    fn colours_a_file_read_around_its_line_numbers() {
        let p = Palette::default_colours();
        let theme = HighlightTheme::default_dark();
        let text = "     1\u{2192}lui a0, $0010\n     2\u{2192}/* two\n     3\u{2192}lines */\n";
        let runs = numbered("mips", text, &p, &theme);
        assert!(runs.windows(2).all(|w| w[0].0.end <= w[1].0.start));
        let at = |w: &str| {
            let start = text.find(w).unwrap();
            runs.iter()
                .find(|(r, _)| r.contains(&start))
                .and_then(|r| r.1.color)
        };
        assert_eq!(at("lui"), Some(p.mnemonic.into()));
        assert_eq!(at("3\u{2192}"), Some(p.punctuation.into()));
        assert_eq!(at("lines */"), Some(p.comment.into()));
    }
}
