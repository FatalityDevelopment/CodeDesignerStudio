//! The text editor's line and selection commands, with VS Code's ids and keys (the web build has them from Monaco):
//! Toggle Line Comment, Toggle Block Comment, Move / Copy Line Up and Down, Add Cursor Above and Below, Add
//! Selection to Next Find Match, Select All Occurrences, Expand / Shrink Selection, Format Document, Go to Line,
//! Change Language Mode and Change End of Line Sequence. Each works on the active text editor: the text work is in
//! the pure functions below (tested), and the edit goes in as one step, so Undo takes it back whole.

use std::ops::Range;

use gpui_kit::{App, Global, SharedString, Window};

use super::files::{self, TextFileEditor};
use crate::{
    platform::{
        commands::{self, Command, RunCommand},
        keybindings,
        menus::{self, MenuEntry},
    },
    workbench::quick_input::{self, QuickPickItem},
};

// ── The text work ────────────────────────────────────────────────────────────

/// The byte range of the whole lines `range` touches (with the last line's newline, when it has one).
pub fn line_block(text: &str, range: &Range<usize>) -> Range<usize> {
    let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
    // A selection that ends at the start of a line does not take that line.
    let end_at = if range.end > range.start && text[..range.end].ends_with('\n') {
        range.end - 1
    } else {
        range.end
    };
    let end = text[end_at..]
        .find('\n')
        .map_or(text.len(), |i| end_at + i + 1);
    start..end.max(start)
}

/// The comment a language's lines start with.
pub fn line_comment(language: &str) -> &'static str {
    match language {
        "python" | "toml" | "yaml" | "bash" | "powershell" | "ruby" => "#",
        "asm" | "mips" | "ini" => ";",
        "lua" | "sql" => "--",
        _ => "//",
    }
}

/// Toggles `token` on every non-blank line of `block`: comments them all unless every one already is (then
/// uncomments), at the block's smallest indent, as VS Code does.
pub fn toggle_line_comment(block: &str, token: &str) -> String {
    let lines: Vec<&str> = block.split_inclusive('\n').collect();
    let content = |l: &str| l.trim_end_matches(['\n', '\r']).to_owned();
    let non_blank: Vec<String> = lines
        .iter()
        .map(|l| content(l))
        .filter(|l| !l.trim().is_empty())
        .collect();
    if non_blank.is_empty() {
        return block.to_owned();
    }
    let all_commented = non_blank.iter().all(|l| l.trim_start().starts_with(token));
    let indent = non_blank
        .iter()
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|l| {
            let body = content(l);
            let ending = &l[body.len()..];
            if body.trim().is_empty() {
                return l.to_string();
            }
            if all_commented {
                let at = body.len() - body.trim_start().len();
                let rest = &body[at + token.len()..];
                let rest = rest.strip_prefix(' ').unwrap_or(rest);
                format!("{}{rest}{ending}", &body[..at])
            } else {
                format!("{}{token} {}{ending}", &body[..indent], &body[indent..])
            }
        })
        .collect()
}

/// The block comment a language has.
pub fn block_comment(language: &str) -> Option<(&'static str, &'static str)> {
    match language {
        "python" | "toml" | "yaml" | "bash" | "plaintext" => None,
        "html" | "markdown" => Some(("<!--", "-->")),
        _ => Some(("/*", "*/")),
    }
}

/// Wraps `text` in the block comment, or takes it off when it is already wrapped.
pub fn toggle_block_comment(text: &str, (open, close): (&str, &str)) -> String {
    let t = text.trim();
    if t.starts_with(open) && t.ends_with(close) && t.len() >= open.len() + close.len() {
        let inner = &t[open.len()..t.len() - close.len()];
        let inner = inner.strip_prefix(' ').unwrap_or(inner);
        let inner = inner.strip_suffix(' ').unwrap_or(inner);
        let lead = &text[..text.len() - text.trim_start().len()];
        let tail = &text[text.trim_end().len()..];
        format!("{lead}{inner}{tail}")
    } else {
        format!("{open} {text} {close}")
    }
}

/// Moves the lines of `block` (a whole-line range of `text`) up or down past the next line: the new text of the
/// range that changes, that range, and where the block's lines now start and end.
pub fn move_lines(
    text: &str,
    block: Range<usize>,
    down: bool,
) -> Option<(Range<usize>, String, Range<usize>)> {
    let ensure_nl = |s: &str| {
        if s.ends_with('\n') {
            s.to_owned()
        } else {
            format!("{s}\n")
        }
    };
    if down {
        if block.end >= text.len() {
            return None;
        }
        let next = line_block(text, &(block.end..block.end));
        let moved = &text[block.clone()];
        let other = &text[next.clone()];
        // The last line has no newline: the block gives up its own.
        let (other, moved) = if other.ends_with('\n') {
            (other.to_owned(), moved.to_owned())
        } else {
            (ensure_nl(other), moved.trim_end_matches('\n').to_owned())
        };
        let new = format!("{other}{moved}");
        let start = block.start + other.len();
        Some((block.start..next.end, new, start..start + moved.len()))
    } else {
        if block.start == 0 {
            return None;
        }
        let prev = line_block(text, &(block.start - 1..block.start - 1));
        let moved = &text[block.clone()];
        let other = &text[prev.clone()];
        let (moved, other) = if moved.ends_with('\n') {
            (moved.to_owned(), other.to_owned())
        } else {
            (ensure_nl(moved), other.trim_end_matches('\n').to_owned())
        };
        let new = format!("{moved}{other}");
        Some((
            prev.start..block.end,
            new,
            prev.start..prev.start + moved.len(),
        ))
    }
}

/// Copies the lines of `block` above or below themselves: the text to put at the block, and where the copy the
/// cursor stays with starts and ends in it.
pub fn copy_lines(text: &str, block: Range<usize>, down: bool) -> (String, Range<usize>) {
    let lines = &text[block.clone()];
    let lines = if lines.ends_with('\n') {
        lines.to_owned()
    } else {
        format!("{lines}\n")
    };
    let original = &text[block.clone()];
    let new = format!("{lines}{original}");
    let at = if down {
        block.start + lines.len()
    } else {
        block.start
    };
    (new, at..at + original.len())
}

/// The ranges of every occurrence of `needle` in `text`.
pub fn occurrences(text: &str, needle: &str) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return Vec::new();
    }
    text.match_indices(needle)
        .map(|(i, m)| i..i + m.len())
        .collect()
}

/// The word at `offset` (letters, digits, underscores, and `$` for registers).
pub fn word_at(text: &str, offset: usize) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(offset, |(i, _)| i);
    let end = text[offset..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(i, _)| offset + i);
    start..end
}

/// The next larger selection around `range`: the word, then the line, then the block of non-blank lines around it,
/// then the whole text.
pub fn expand_selection(text: &str, range: &Range<usize>) -> Range<usize> {
    let word = word_at(text, range.start);
    if word.start <= range.start && word.end >= range.end && word != *range && !word.is_empty() {
        return word;
    }
    let line = line_block(text, range);
    let line_body =
        line.start..text[line.clone()].trim_end_matches(['\n', '\r']).len() + line.start;
    if line_body.start <= range.start && line_body.end >= range.end && line_body != *range {
        return line_body;
    }
    // The paragraph: lines up to the blank ones around it.
    let mut start = line.start;
    while start > 0 {
        let prev = line_block(text, &(start - 1..start - 1));
        if text[prev.clone()].trim().is_empty() {
            break;
        }
        start = prev.start;
    }
    let mut end = line.end;
    while end < text.len() {
        let next = line_block(text, &(end..end));
        if text[next.clone()].trim().is_empty() {
            break;
        }
        end = next.end;
    }
    let paragraph = start..text[..end].trim_end_matches(['\n', '\r']).len();
    if paragraph.start <= range.start && paragraph.end >= range.end && paragraph != *range {
        return paragraph;
    }
    0..text.len()
}

/// The text formatted: JSON pretty-printed, anything else with trailing spaces trimmed and one final newline.
pub fn format_document(text: &str, language: &str) -> String {
    if language == "json"
        && let Ok(v) = serde_json::from_str::<serde_json::Value>(text)
        && let Ok(pretty) = serde_json::to_string_pretty(&v)
    {
        return format!("{pretty}\n");
    }
    let crlf = text.contains("\r\n");
    let nl = if crlf { "\r\n" } else { "\n" };
    let mut lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    if lines.is_empty() {
        return String::new();
    }
    format!("{}{nl}", lines.join(nl))
}

/// "12", "12:5" or "12,5" as a 0-based line and column.
pub fn parse_line_column(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.trim().split([':', ',']);
    let line: u32 = parts.next()?.trim().parse().ok()?;
    let column: u32 = parts
        .next()
        .map(|c| c.trim().parse().unwrap_or(1))
        .unwrap_or(1);
    Some((line.max(1) - 1, column.max(1) - 1))
}

// ── Running them on the active editor ────────────────────────────────────────

/// The previous selections Expand Selection grew from, so Shrink goes back through them.
#[derive(Default)]
struct Expansions(Vec<Range<usize>>);
impl Global for Expansions {}

fn active(cx: &App) -> Option<gpui_kit::Entity<TextFileEditor>> {
    files::active_text_editor(cx)
}

/// Replaces `range` with `text` as one undoable edit, then selects `then`.
fn edit(
    editor: &gpui_kit::Entity<TextFileEditor>,
    range: Range<usize>,
    text: String,
    then: Range<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    let state = editor.read(cx).state.clone();
    state.update(cx, |s, cx| {
        s.set_selected_range(range, cx);
        s.replace(text, window, cx);
        s.set_selected_range(then, cx);
        s.focus(window, cx);
    });
}

fn with_text(
    cx: &App,
) -> Option<(
    gpui_kit::Entity<TextFileEditor>,
    String,
    Range<usize>,
    &'static str,
)> {
    let editor = active(cx)?;
    let e = editor.read(cx);
    let state = e.state.read(cx);
    Some((
        editor.clone(),
        state.value().to_string(),
        state.selected_range(),
        e.language,
    ))
}

fn comment_line(window: &mut Window, cx: &mut App) {
    let Some((editor, text, range, language)) = with_text(cx) else {
        return;
    };
    let block = line_block(&text, &range);
    let new = toggle_line_comment(&text[block.clone()], line_comment(language));
    let end = block.start + new.trim_end_matches('\n').len();
    edit(&editor, block.clone(), new, block.start..end, window, cx);
}

fn comment_block(window: &mut Window, cx: &mut App) {
    let Some((editor, text, range, language)) = with_text(cx) else {
        return;
    };
    let Some(pair) = block_comment(language) else {
        comment_line(window, cx);
        return;
    };
    let range = if range.is_empty() {
        line_block(&text, &range)
    } else {
        range
    };
    let selected = text[range.clone()].trim_end_matches('\n').to_owned();
    let range = range.start..range.start + selected.len();
    let new = toggle_block_comment(&selected, pair);
    let end = range.start + new.len();
    edit(&editor, range.clone(), new, range.start..end, window, cx);
}

fn move_line(down: bool, window: &mut Window, cx: &mut App) {
    let Some((editor, text, range, _)) = with_text(cx) else {
        return;
    };
    let block = line_block(&text, &range);
    let Some((changed, new, moved)) = move_lines(&text, block.clone(), down) else {
        return;
    };
    // The selection moves with its lines.
    let shift = moved.start as isize - block.start as isize;
    let sel = (range.start as isize + shift) as usize..(range.end as isize + shift) as usize;
    edit(&editor, changed, new, sel, window, cx);
}

fn copy_line(down: bool, window: &mut Window, cx: &mut App) {
    let Some((editor, text, range, _)) = with_text(cx) else {
        return;
    };
    let block = line_block(&text, &range);
    let (new, at) = copy_lines(&text, block.clone(), down);
    let shift = at.start - block.start;
    edit(
        &editor,
        block,
        new,
        range.start + shift..range.end + shift,
        window,
        cx,
    );
}

fn add_next_match(window: &mut Window, cx: &mut App) {
    let Some((editor, text, range, _)) = with_text(cx) else {
        return;
    };
    let state = editor.read(cx).state.clone();
    // Nothing selected: the word under the cursor is.
    if range.is_empty() {
        let word = word_at(&text, range.start);
        state.update(cx, |s, cx| s.set_selected_range(word, cx));
        return;
    }
    let needle = &text[range.clone()];
    let taken: Vec<Range<usize>> = state
        .read(cx)
        .selections()
        .into_iter()
        .map(|(r, _)| r)
        .collect();
    let all = occurrences(&text, needle);
    let after = all
        .iter()
        .find(|r| r.start >= range.end && !taken.contains(r))
        .or_else(|| all.iter().find(|r| !taken.contains(r)))
        .cloned();
    if let Some(next) = after {
        state.update(cx, |s, cx| {
            s.add_selection(next, cx);
            s.focus(window, cx);
        });
    }
}

fn select_highlights(window: &mut Window, cx: &mut App) {
    let Some((editor, text, range, _)) = with_text(cx) else {
        return;
    };
    let needle_range = if range.is_empty() {
        word_at(&text, range.start)
    } else {
        range
    };
    let all = occurrences(&text, &text[needle_range]);
    let state = editor.read(cx).state.clone();
    state.update(cx, |s, cx| {
        for r in all {
            s.add_selection(r, cx);
        }
        s.focus(window, cx);
    });
}

fn smart_select(grow: bool, window: &mut Window, cx: &mut App) {
    let Some((editor, text, range, _)) = with_text(cx) else {
        return;
    };
    let next = if grow {
        cx.default_global::<Expansions>().0.push(range.clone());
        expand_selection(&text, &range)
    } else {
        match cx.default_global::<Expansions>().0.pop() {
            Some(r) if r.end <= text.len() => r,
            _ => return,
        }
    };
    let state = editor.read(cx).state.clone();
    state.update(cx, |s, cx| {
        s.set_selected_range(next, cx);
        s.focus(window, cx);
    });
}

fn format(window: &mut Window, cx: &mut App) {
    let Some((editor, text, _, language)) = with_text(cx) else {
        return;
    };
    let new = format_document(&text, language);
    if new != text {
        edit(&editor, 0..text.len(), new, 0..0, window, cx);
    }
}

fn go_to_line(window: &mut Window, cx: &mut App) {
    let Some(editor) = active(cx) else { return };
    let lines = editor
        .read(cx)
        .state
        .read(cx)
        .value()
        .lines()
        .count()
        .max(1);
    quick_input::prompt(
        format!("Go to line: type a line number between 1 and {lines} (line:column)"),
        move |text, window, cx| {
            if let Some((line, character)) = parse_line_column(&text) {
                let state = editor.read(cx).state.clone();
                state.update(cx, |s, cx| {
                    s.set_cursor_position(
                        gpui_kit::component::input::Position { line, character },
                        window,
                        cx,
                    )
                });
            }
        },
        window,
        cx,
    );
}

/// The languages Change Language Mode offers: id and name.
const LANGUAGES: [(&str, &str); 16] = [
    ("plaintext", "Plain Text"),
    ("cds", "Code Designer Script"),
    ("rust", "Rust"),
    ("json", "JSON"),
    ("javascript", "JavaScript"),
    ("typescript", "TypeScript"),
    ("tsx", "TypeScript JSX"),
    ("toml", "TOML"),
    ("markdown", "Markdown"),
    ("c", "C"),
    ("cpp", "C++"),
    ("python", "Python"),
    ("yaml", "YAML"),
    ("html", "HTML"),
    ("css", "CSS"),
    ("bash", "Shell Script"),
];

fn change_language(window: &mut Window, cx: &mut App) {
    if active(cx).is_none() {
        return;
    }
    let items = LANGUAGES
        .iter()
        .map(|(id, name)| QuickPickItem {
            label: format!("{name}  ({id})").into(),
            keys: None,
            keywords: vec![(*id).into()],
            run: RunCommand::with_arg("workbench.action.editor.setLanguage", *id),
        })
        .collect();
    quick_input::show("Select Language Mode", items, window, cx);
}

fn set_language(id: SharedString, cx: &mut App) {
    let Some(editor) = active(cx) else { return };
    let Some((language, _)) = LANGUAGES.iter().find(|(l, _)| *l == id.as_ref()) else {
        return;
    };
    editor.update(cx, |e, cx| e.set_language(language, cx));
}

fn change_eol(window: &mut Window, cx: &mut App) {
    if active(cx).is_none() {
        return;
    }
    let items = [("LF", "\n"), ("CRLF", "\r\n")]
        .iter()
        .map(|(name, _)| QuickPickItem {
            label: (*name).into(),
            keys: None,
            keywords: vec![],
            run: RunCommand::with_arg("workbench.action.editor.setEOL", *name),
        })
        .collect();
    quick_input::show("Select End of Line Sequence", items, window, cx);
}

fn set_eol(name: SharedString, window: &mut Window, cx: &mut App) {
    let Some((editor, text, _, _)) = with_text(cx) else {
        return;
    };
    let lf = text.replace("\r\n", "\n");
    let new = if name.as_ref() == "CRLF" {
        lf.replace('\n', "\r\n")
    } else {
        lf
    };
    if new != text {
        edit(&editor, 0..text.len(), new, 0..0, window, cx);
    }
}

/// Runs one of the editor's own actions by name (those gpui-component does not export).
fn editor_action(name: &str, window: &mut Window, cx: &mut App) {
    if let Ok(action) = cx.build_action(name, None) {
        files::run_editor_action(action, window, cx);
    }
}

type Run = fn(&mut Window, &mut App);
/// A command: its id, title, keys, menu (menu, group, order), and what it does.
type EditorCommand = (
    &'static str,
    &'static str,
    &'static [&'static str],
    Option<(&'static str, &'static str, f32)>,
    Run,
);

pub fn activate(cx: &mut App) {
    let has_text = |cx: &App| active(cx).is_some();
    let list: [EditorCommand; 16] = [
        (
            "editor.action.commentLine",
            "Toggle Line Comment",
            &["ctrl+/"],
            Some(("edit", "5_insert", 1.)),
            comment_line,
        ),
        (
            "editor.action.blockComment",
            "Toggle Block Comment",
            &["shift+alt+a"],
            Some(("edit", "5_insert", 2.)),
            comment_block,
        ),
        (
            "editor.action.moveLinesUpAction",
            "Move Line Up",
            &["alt+up"],
            Some(("selection", "3_lines", 3.)),
            |w, cx| move_line(false, w, cx),
        ),
        (
            "editor.action.moveLinesDownAction",
            "Move Line Down",
            &["alt+down"],
            Some(("selection", "3_lines", 4.)),
            |w, cx| move_line(true, w, cx),
        ),
        (
            "editor.action.copyLinesUpAction",
            "Copy Line Up",
            &["shift+alt+up"],
            Some(("selection", "3_lines", 1.)),
            |w, cx| copy_line(false, w, cx),
        ),
        (
            "editor.action.copyLinesDownAction",
            "Copy Line Down",
            &["shift+alt+down"],
            Some(("selection", "3_lines", 2.)),
            |w, cx| copy_line(true, w, cx),
        ),
        (
            "editor.action.insertCursorAbove",
            "Add Cursor Above",
            &["ctrl+alt+up"],
            Some(("selection", "4_cursors", 1.)),
            |w, cx| editor_action("input::AddCursorAbove", w, cx),
        ),
        (
            "editor.action.insertCursorBelow",
            "Add Cursor Below",
            &["ctrl+alt+down"],
            Some(("selection", "4_cursors", 2.)),
            |w, cx| editor_action("input::AddCursorBelow", w, cx),
        ),
        (
            "editor.action.addSelectionToNextFindMatch",
            "Add Next Occurrence",
            &["ctrl+d"],
            Some(("selection", "4_cursors", 3.)),
            add_next_match,
        ),
        (
            "editor.action.selectHighlights",
            "Select All Occurrences",
            &["ctrl+shift+l"],
            Some(("selection", "4_cursors", 4.)),
            select_highlights,
        ),
        (
            "editor.action.smartSelect.expand",
            "Expand Selection",
            &["shift+alt+right"],
            Some(("selection", "2_expand", 1.)),
            |w, cx| smart_select(true, w, cx),
        ),
        (
            "editor.action.smartSelect.shrink",
            "Shrink Selection",
            &["shift+alt+left"],
            Some(("selection", "2_expand", 2.)),
            |w, cx| smart_select(false, w, cx),
        ),
        (
            "editor.action.formatDocument",
            "Format Document",
            &["shift+alt+f"],
            None,
            format,
        ),
        (
            "workbench.action.gotoLine",
            "Go to Line/Column…",
            &["ctrl+g"],
            Some(("go", "4_line", 1.)),
            go_to_line,
        ),
        (
            "workbench.action.editor.changeLanguageMode",
            "Change Language Mode",
            &["ctrl+k m"],
            None,
            change_language,
        ),
        (
            "workbench.action.editor.changeEOL",
            "Change End of Line Sequence",
            &[],
            None,
            change_eol,
        ),
    ];
    for (id, title, keys, menu, run) in list {
        commands::register(cx, Command::new(id, title, run).enabled(has_text));
        for key in keys.iter().rev() {
            // The editor selects by word on Shift+Alt+Left/Right itself: these take the keys while it has focus.
            if id.starts_with("editor.action.smartSelect") {
                keybindings::register_in(cx, key, id, "Input");
            } else {
                keybindings::register(cx, key, id);
            }
        }
        if let Some((m, group, order)) = menu {
            menus::register(cx, MenuEntry::new(m, group, order, id));
        }
    }
    commands::register(
        cx,
        Command::with_arg(
            "workbench.action.editor.setLanguage",
            "Set Language Mode",
            |arg, _, cx| {
                if let Some(id) = arg {
                    set_language(id, cx)
                }
            },
        )
        .hidden(),
    );
    commands::register(
        cx,
        Command::with_arg(
            "workbench.action.editor.setEOL",
            "Set End of Line Sequence",
            |arg, window, cx| {
                if let Some(name) = arg {
                    set_eol(name, window, cx)
                }
            },
        )
        .hidden(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_whole_lines_a_selection_touches() {
        let t = "one\ntwo\nthree";
        assert_eq!(line_block(t, &(5..5)), 4..8);
        assert_eq!(line_block(t, &(1..6)), 0..8);
        assert_eq!(line_block(t, &(9..9)), 8..13);
        // Ending at the start of a line does not take it.
        assert_eq!(line_block(t, &(0..4)), 0..4);
    }

    #[test]
    fn toggles_line_comments_at_the_smallest_indent() {
        assert_eq!(
            toggle_line_comment("  a\n    b\n", "//"),
            "  // a\n  //   b\n"
        );
        assert_eq!(
            toggle_line_comment("  // a\n  //   b\n", "//"),
            "  a\n    b\n"
        );
        assert_eq!(toggle_line_comment("a\n\nb", "#"), "# a\n\n# b");
        assert_eq!(toggle_block_comment("x = 1", ("/*", "*/")), "/* x = 1 */");
        assert_eq!(toggle_block_comment("/* x = 1 */", ("/*", "*/")), "x = 1");
    }

    #[test]
    fn moves_and_copies_lines() {
        let t = "a\nb\nc";
        let (range, new, moved) = move_lines(t, 2..4, false).unwrap();
        assert_eq!((range.clone(), new.as_str(), moved), (0..4, "b\na\n", 0..2));
        let mut s = t.to_owned();
        s.replace_range(range, &new);
        assert_eq!(s, "b\na\nc");
        let (range, new, _) = move_lines(t, 2..4, true).unwrap();
        let mut s = t.to_owned();
        s.replace_range(range, &new);
        assert_eq!(s, "a\nc\nb");
        assert!(move_lines(t, 0..2, false).is_none());
        let (new, at) = copy_lines(t, 4..5, true);
        let mut s = t.to_owned();
        s.replace_range(4..5, &new);
        assert_eq!((s.as_str(), at), ("a\nb\nc\nc", 6..7));
    }

    #[test]
    fn grows_a_selection_word_line_paragraph_all() {
        let t = "lw $t0, 4($sp)\nnop\n\nend";
        let word = expand_selection(t, &(4..4));
        assert_eq!(&t[word.clone()], "$t0");
        let line = expand_selection(t, &word);
        assert_eq!(&t[line.clone()], "lw $t0, 4($sp)");
        let para = expand_selection(t, &line);
        assert_eq!(&t[para.clone()], "lw $t0, 4($sp)\nnop");
        assert_eq!(expand_selection(t, &para), 0..t.len());
    }

    #[test]
    fn formats_and_reads_line_numbers() {
        assert_eq!(format_document("{\"a\":1}", "json"), "{\n  \"a\": 1\n}\n");
        assert_eq!(format_document("a  \nb\t\n\n\n", "plaintext"), "a\nb\n");
        assert_eq!(parse_line_column("12"), Some((11, 0)));
        assert_eq!(parse_line_column("3:7"), Some((2, 6)));
        assert_eq!(parse_line_column("x"), None);
        assert_eq!(occurrences("a.a.a", "a").len(), 3);
    }
}
