//! The integrated terminal (`web/src/contrib/terminal/*` plus `server/src/terminal.ts`): shells run in Windows'
//! ConPTY through `alacritty_terminal` (the terminal engine Zed uses), drawn cell by cell in the editor font.
//! No server: the PTY belongs to this process.

use std::{borrow::Cow, cell::Cell, collections::HashMap, path::PathBuf, rc::Rc, sync::Arc};

use alacritty_terminal::{
    event::{Event as TermEvent, EventListener, WindowSize},
    event_loop::{EventLoop, EventLoopSender, Msg},
    grid::Scroll,
    index::{Column, Line, Point as Place, Side},
    selection::{Selection, SelectionType},
    sync::FairMutex,
    term::{Config, Term, TermMode, cell::Flags, test::TermSize},
    tty,
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};
use futures::{StreamExt, channel::mpsc};
use gpui_kit::{
    AnyElement, App, AppContext, Bounds, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    FontWeight, Global, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement, Pixels, Point, Render, Rgba, ScrollEvent,
    SharedString, StatefulInteractiveElement, Styled, StyledText, TextRun, Window, canvas, div,
    font, px, rgb,
};

use crate::{
    base::icons::{self, icon16},
    platform::{
        commands::{self, Command},
        contributions::{self, Location, View, ViewContainer},
        keybindings,
        menus::{self, MenuEntry},
        output,
    },
    theme,
    workbench::{self, parts},
};

/// `terminal.integrated.fontSize`, and a line height in proportion (19px at 14px, as the web build's xterm).
fn font_size(cx: &App) -> f32 {
    crate::platform::configuration::get_f64(cx, "terminal.integrated.fontSize").clamp(6., 100.)
        as f32
}

fn line_height(cx: &App) -> f32 {
    (font_size(cx) * 19. / 14.).round()
}

const LINE_HEIGHT: f32 = 19.;

// ── Shell profiles (as `detectProfiles` in server/src/terminal.ts) ───────────────────────────────────────────────

#[derive(Clone)]
struct Profile {
    name: &'static str,
    path: PathBuf,
    args: Vec<String>,
}

fn on_path(exe: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?
        .to_str()?
        .split(';')
        .map(|d| PathBuf::from(d).join(exe))
        .find(|p| p.is_file())
}

fn profiles() -> Vec<Profile> {
    let root =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
    let mut list = Vec::new();
    let pwsh = on_path("pwsh.exe");
    if let Some(path) = &pwsh {
        list.push(Profile {
            name: "PowerShell",
            path: path.clone(),
            args: vec!["-NoLogo".into()],
        });
    }
    list.push(Profile {
        name: if pwsh.is_some() {
            "Windows PowerShell"
        } else {
            "PowerShell"
        },
        path: root
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe"),
        args: vec!["-NoLogo".into()],
    });
    list.push(Profile {
        name: "Command Prompt",
        path: root.join("System32").join("cmd.exe"),
        args: vec![],
    });
    let git_bash = std::env::var_os("ProgramFiles")
        .map(|p| PathBuf::from(p).join("Git").join("bin").join("bash.exe"));
    if let Some(path) = git_bash.filter(|p| p.is_file()) {
        list.push(Profile {
            name: "Git Bash",
            path,
            args: vec!["--login".into(), "-i".into()],
        });
    }
    list.into_iter().filter(|p| p.path.is_file()).collect()
}

// ── One terminal ─────────────────────────────────────────────────────────────

#[derive(Clone)]
struct Listener(mpsc::UnboundedSender<TermEvent>);

impl EventListener for Listener {
    fn send_event(&self, event: TermEvent) {
        let _ = self.0.unbounded_send(event);
    }
}

pub struct TerminalInstance {
    id: usize,
    title: SharedString,
    term: Arc<FairMutex<Term<Listener>>>,
    pty: EventLoopSender,
    focus: FocusHandle,
    size: (usize, usize),
    cell_width: f32,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    exited: bool,
    wheel: parts::Wheel,
    /// The mouse is selecting: it went down here.
    selecting: bool,
}

type Started = (
    Arc<FairMutex<Term<Listener>>>,
    EventLoopSender,
    mpsc::UnboundedReceiver<TermEvent>,
);

/// Starts `profile` in a ConPTY with its PTY reader thread.
fn start(id: usize, profile: &Profile, cwd: Option<PathBuf>) -> std::io::Result<Started> {
    let (cols, lines) = (80usize, 24usize);
    let options = tty::Options {
        shell: Some(tty::Shell::new(
            profile.path.display().to_string(),
            profile.args.clone(),
        )),
        working_directory: cwd,
        drain_on_exit: true,
        env: HashMap::from([("TERM_PROGRAM".to_owned(), "vscode".to_owned())]),
        #[cfg(windows)]
        escape_args: true,
    };
    let window_size = WindowSize {
        num_lines: lines as u16,
        num_cols: cols as u16,
        cell_width: 8,
        cell_height: LINE_HEIGHT as u16,
    };
    let pty = tty::new(&options, window_size, id as u64)?;
    let (tx, rx) = mpsc::unbounded();
    let listener = Listener(tx);
    let term = Arc::new(FairMutex::new(Term::new(
        Config::default(),
        &TermSize::new(cols, lines),
        listener.clone(),
    )));
    let event_loop = EventLoop::new(term.clone(), listener, pty, false, false)?;
    let sender = event_loop.channel();
    event_loop.spawn();
    Ok((term, sender, rx))
}

/// The cell at `x`, `y` (in cells from the top left), and which half of it, of a terminal scrolled back `offset`
/// lines. A mouse outside is at the nearest cell.
fn cell_at(x: f32, y: f32, (cols, lines): (usize, usize), offset: usize) -> (Place, Side) {
    let column = (x.max(0.) as usize).min(cols - 1);
    let line = (y.max(0.) as usize).min(lines - 1) as i32 - offset as i32;
    let side = if x - column as f32 >= 0.5 {
        Side::Right
    } else {
        Side::Left
    };
    (Place::new(Line(line), Column(column)), side)
}

impl TerminalInstance {
    fn new(id: usize, title: &'static str, started: Started, cx: &mut Context<Self>) -> Self {
        let (term, sender, mut rx) = started;
        // Events from the PTY thread: redraw on output, title changes, writes back to the shell, exit.
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                let alive = this
                    .update(cx, |this: &mut TerminalInstance, cx| {
                        match event {
                            TermEvent::Title(title) => this.title = title.into(),
                            TermEvent::PtyWrite(text) => this.write(text.into_bytes()),
                            TermEvent::Exit | TermEvent::ChildExit(_) => this.exited = true,
                            _ => {}
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();
        Self {
            id,
            title: title.into(),
            term,
            pty: sender,
            focus: cx.focus_handle(),
            size: (80, 24),
            cell_width: 8.,
            bounds: Rc::new(Cell::new(None)),
            exited: false,
            wheel: Default::default(),
            selecting: false,
        }
    }

    /// The cell under the mouse (as scrolled), and which half of it.
    fn place(&self, at: Point<Pixels>, cx: &App) -> Option<(Place, Side)> {
        let bounds = self.bounds.get()?;
        let x = f32::from(at.x - bounds.origin.x) / self.cell_width;
        let y = f32::from(at.y - bounds.origin.y) / line_height(cx);
        let offset = self.term.lock().grid().display_offset();
        Some(cell_at(x, y, self.size, offset))
    }

    fn on_mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        if let Some((place, side)) = self.place(e.position, cx) {
            let mut term = self.term.lock();
            match (&mut term.selection, e.modifiers.shift) {
                (Some(selection), true) => selection.update(place, side),
                (selection, _) => {
                    let kind = match e.click_count {
                        1 => SelectionType::Simple,
                        2 => SelectionType::Semantic,
                        _ => SelectionType::Lines,
                    };
                    *selection = Some(Selection::new(kind, place, side));
                }
            }
            drop(term);
            self.selecting = true;
        }
        cx.notify();
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.pressed_button != Some(MouseButton::Left) {
            self.selecting = false;
        } else if self.selecting
            && let Some((place, side)) = self.place(e.position, cx)
        {
            if let Some(selection) = &mut self.term.lock().selection {
                selection.update(place, side);
            }
            cx.notify();
        }
    }

    /// The selected text; None when nothing is.
    fn selected(&self) -> Option<String> {
        self.term
            .lock()
            .selection_to_string()
            .filter(|t| !t.is_empty())
    }

    /// Copies the selected text and lets it go; false when nothing is selected.
    fn copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.selected() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.term.lock().selection = None;
        cx.notify();
        true
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) else {
            return;
        };
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let data = if bracketed {
            // The end marker inside the text would end the paste early, and run the rest.
            format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
        } else {
            text
        };
        self.term.lock().selection = None;
        self.write(data.into_bytes());
        cx.notify();
    }

    fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let _ = self.pty.send(Msg::Input(bytes.into()));
    }

    fn clear(&mut self) {
        // As VS Code's Clear: the shell redraws its prompt after a form feed (Ctrl+L).
        self.term.lock().grid_mut().clear_history();
        self.write(&b"\x0c"[..]);
    }

    /// Fits the terminal to its bounds (measured last frame) in whole cells.
    fn fit(&mut self, window: &mut Window, cx: &App) {
        let Some(bounds) = self.bounds.get() else {
            return;
        };
        let (font_size, line_height) = (font_size(cx), line_height(cx));
        let font_id = window.text_system().resolve_font(&font(theme::MONO_FONT));
        if let Ok(advance) = window.text_system().advance(font_id, px(font_size), 'm') {
            self.cell_width = f32::from(advance.width).max(1.);
        }
        let cols = ((f32::from(bounds.size.width) / self.cell_width).floor() as usize).max(2);
        let lines = ((f32::from(bounds.size.height) / line_height).floor() as usize).max(1);
        if (cols, lines) != self.size {
            self.size = (cols, lines);
            self.term.lock().resize(TermSize::new(cols, lines));
            let _ = self.pty.send(Msg::Resize(WindowSize {
                num_lines: lines as u16,
                num_cols: cols as u16,
                cell_width: self.cell_width as u16,
                cell_height: line_height as u16,
            }));
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let m = &ks.modifiers;
        // Keys the workbench keeps (VS Code's `terminal.integrated.commandsToSkipShell`).
        let skip = (m.control
            && !m.alt
            && matches!(
                ks.key.as_str(),
                "p" | "`" | "b" | "j" | "tab" | "pageup" | "pagedown" | "e"
            ))
            || (m.control && m.shift && matches!(ks.key.as_str(), "p" | "e" | "u" | "`"))
            || ks.key == "f1";
        if skip {
            return;
        }
        let app_cursor = self.term.lock().mode().contains(TermMode::APP_CURSOR);
        let arrow = |c: char| {
            if app_cursor {
                format!("\x1bO{c}")
            } else {
                format!("\x1b[{c}")
            }
        };
        let bytes: Option<Vec<u8>> = match ks.key.as_str() {
            "enter" => Some(b"\r".to_vec()),
            "backspace" => Some(if m.control {
                b"\x17".to_vec()
            } else {
                b"\x7f".to_vec()
            }),
            "tab" if m.shift => Some(b"\x1b[Z".to_vec()),
            "tab" => Some(b"\t".to_vec()),
            "escape" => Some(b"\x1b".to_vec()),
            "up" => Some(arrow('A').into_bytes()),
            "down" => Some(arrow('B').into_bytes()),
            "right" if m.control => Some(b"\x1b[1;5C".to_vec()),
            "left" if m.control => Some(b"\x1b[1;5D".to_vec()),
            "right" => Some(arrow('C').into_bytes()),
            "left" => Some(arrow('D').into_bytes()),
            "home" => Some(b"\x1b[H".to_vec()),
            "end" => Some(b"\x1b[F".to_vec()),
            "pageup" => Some(b"\x1b[5~".to_vec()),
            "pagedown" => Some(b"\x1b[6~".to_vec()),
            "delete" => Some(b"\x1b[3~".to_vec()),
            // As VS Code's terminal on Windows: Ctrl+C copies what is selected, else it interrupts.
            "c" if m.control && !m.alt && (self.copy(cx) || m.shift) => {
                cx.stop_propagation();
                return;
            }
            "insert" if m.control => {
                self.copy(cx);
                cx.stop_propagation();
                return;
            }
            "v" if m.control => {
                self.paste(cx);
                cx.stop_propagation();
                return;
            }
            "insert" if m.shift => {
                self.paste(cx);
                cx.stop_propagation();
                return;
            }
            "insert" => Some(b"\x1b[2~".to_vec()),
            key if m.control && key.len() == 1 => {
                let c = key.as_bytes()[0];
                match c {
                    b'a'..=b'z' => Some(vec![c - b'a' + 1]),
                    b'[' => Some(vec![0x1b]),
                    b'\\' => Some(vec![0x1c]),
                    b']' => Some(vec![0x1d]),
                    b' ' | b'2' | b'@' => Some(vec![0]),
                    _ => None,
                }
            }
            key if key.starts_with('f') && key.len() <= 3 && key[1..].parse::<u8>().is_ok() => {
                let n: u8 = key[1..].parse().unwrap_or(0);
                let seq = match n {
                    1 => "\x1bOP",
                    2 => "\x1bOQ",
                    3 => "\x1bOR",
                    4 => "\x1bOS",
                    5 => "\x1b[15~",
                    6 => "\x1b[17~",
                    7 => "\x1b[18~",
                    8 => "\x1b[19~",
                    9 => "\x1b[20~",
                    10 => "\x1b[21~",
                    11 => "\x1b[23~",
                    12 => "\x1b[24~",
                    _ => "",
                };
                (!seq.is_empty()).then(|| seq.as_bytes().to_vec())
            }
            _ => ks.key_char.as_ref().map(|text| {
                let mut v = Vec::new();
                if m.alt {
                    v.push(0x1b);
                }
                v.extend_from_slice(text.as_bytes());
                v
            }),
        };
        if let Some(bytes) = bytes {
            // Typing scrolls back to the prompt, as in VS Code.
            {
                let mut term = self.term.lock();
                term.scroll_display(Scroll::Bottom);
                term.selection = None;
            }
            self.write(bytes);
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let lines = self.wheel.rows(event, LINE_HEIGHT) as i32;
        if lines != 0 {
            self.term.lock().scroll_display(Scroll::Delta(-lines));
            cx.notify();
        }
    }
}

impl Focusable for TerminalInstance {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// VS Code's Dark Modern terminal colours (`terminal.ansi*`).
fn named(c: NamedColor) -> Rgba {
    use NamedColor::*;
    rgb(match c {
        Black | DimBlack => 0x000000,
        Red | DimRed => 0xcd3131,
        Green | DimGreen => 0x0dbc79,
        Yellow | DimYellow => 0xe5e510,
        Blue | DimBlue => 0x2472c8,
        Magenta | DimMagenta => 0xbc3fbc,
        Cyan | DimCyan => 0x11a8cd,
        White | DimWhite => 0xe5e5e5,
        BrightBlack => 0x666666,
        BrightRed => 0xf14c4c,
        BrightGreen => 0x23d18b,
        BrightYellow => 0xf5f543,
        BrightBlue => 0x3b8eea,
        BrightMagenta => 0xd670d6,
        BrightCyan => 0x29b8db,
        BrightWhite => 0xe5e5e5,
        Foreground | BrightForeground | DimForeground => 0xcccccc,
        Background => 0x181818,
        Cursor => 0xffffff,
    })
}

fn indexed(i: u8) -> Rgba {
    match i {
        0..=15 => {
            const ORDER: [NamedColor; 16] = [
                NamedColor::Black,
                NamedColor::Red,
                NamedColor::Green,
                NamedColor::Yellow,
                NamedColor::Blue,
                NamedColor::Magenta,
                NamedColor::Cyan,
                NamedColor::White,
                NamedColor::BrightBlack,
                NamedColor::BrightRed,
                NamedColor::BrightGreen,
                NamedColor::BrightYellow,
                NamedColor::BrightBlue,
                NamedColor::BrightMagenta,
                NamedColor::BrightCyan,
                NamedColor::BrightWhite,
            ];
            named(ORDER[i as usize])
        }
        16..=231 => {
            let i = i - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            rgb((step(i / 36) << 16) | (step((i / 6) % 6) << 8) | step(i % 6))
        }
        _ => {
            let v = 8 + (i as u32 - 232) * 10;
            rgb((v << 16) | (v << 8) | v)
        }
    }
}

fn color(c: Color, overrides: &alacritty_terminal::term::color::Colors) -> Rgba {
    match c {
        Color::Spec(Rgb { r, g, b }) => rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32),
        Color::Named(n) => overrides[n]
            .map(|Rgb { r, g, b }| rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32))
            .unwrap_or_else(|| named(n)),
        Color::Indexed(i) => overrides[i as usize]
            .map(|Rgb { r, g, b }| rgb(((r as u32) << 16) | ((g as u32) << 8) | b as u32))
            .unwrap_or_else(|| indexed(i)),
    }
}

impl Render for TerminalInstance {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fit(window, cx);
        let (font_size, line_height) = (font_size(cx), line_height(cx));
        let focused = self.focus.is_focused(window);
        let mono = font(theme::MONO_FONT);
        let (_, lines) = self.size;
        let mut rows: Vec<(String, Vec<TextRun>)> = Vec::with_capacity(lines);
        let cursor;
        let display_offset;
        {
            let term = self.term.lock();
            let content = term.renderable_content();
            cursor = content.cursor;
            display_offset = content.display_offset;
            let colors = content.colors;
            let selection = content.selection;
            let mut current_line: Option<Line> = None;
            for indexed in content.display_iter {
                if current_line != Some(indexed.point.line) {
                    current_line = Some(indexed.point.line);
                    rows.push((String::new(), Vec::new()));
                }
                let cell = &indexed.cell;
                if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                    continue;
                }
                let (mut fg, mut bg) = (color(cell.fg, colors), color(cell.bg, colors));
                if cell.flags.contains(Flags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if selection.is_some_and(|s| s.contains(indexed.point)) {
                    bg = rgb(0x264f78);
                }
                let at_cursor = focused
                    && display_offset == 0
                    && cursor.shape != CursorShape::Hidden
                    && indexed.point.line == cursor.point.line
                    && indexed.point.column == cursor.point.column;
                if at_cursor {
                    (fg, bg) = (rgb(0x181818), rgb(0xffffff));
                }
                let (text, runs) = rows.last_mut().expect("a row");
                let ch = if cell.c == '\0' || cell.c == '\t' {
                    ' '
                } else {
                    cell.c
                };
                let start = text.len();
                text.push(ch);
                let len = text.len() - start;
                let mut f = mono.clone();
                if cell.flags.contains(Flags::BOLD) {
                    f.weight = FontWeight::BOLD;
                }
                let background = (bg != named(NamedColor::Background)).then(|| Hsla::from(bg));
                match runs.last_mut() {
                    Some(last)
                        if last.font == f
                            && last.color == Hsla::from(fg)
                            && last.background_color == background =>
                    {
                        last.len += len
                    }
                    _ => runs.push(TextRun {
                        len,
                        font: f,
                        color: fg.into(),
                        background_color: background,
                        underline: None,
                        strikethrough: None,
                    }),
                }
            }
        }
        let bounds = self.bounds.clone();
        div()
            .id(("terminal", self.id))
            .key_context("Terminal")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            // terminal.integrated.rightClickBehavior's default on Windows: copy what is selected, else paste.
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    this.focus.focus(window, cx);
                    if !this.copy(cx) {
                        this.paste(cx);
                    }
                }),
            )
            .relative()
            .size_full()
            .overflow_hidden()
            .font_family(theme::MONO_FONT)
            .text_size(px(font_size))
            .line_height(px(line_height))
            .child(
                canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .children(rows.into_iter().map(|(text, runs)| {
                div()
                    .h(px(line_height))
                    .whitespace_nowrap()
                    .child(StyledText::new(text).with_runs(runs))
            }))
    }
}

// ── The Terminal panel ───────────────────────────────────────────────────────

#[derive(Default)]
struct Terminals {
    list: Vec<Entity<TerminalInstance>>,
    active: Option<usize>,
    next_id: usize,
}

impl Global for Terminals {}

/// The text on a terminal's screen (as scrolled), its lines' ends trimmed and blank lines at the end left out.
fn screen_text(t: &TerminalInstance) -> String {
    let term = t.term.lock();
    let mut rows: Vec<String> = Vec::new();
    let mut current = None;
    for indexed in term.renderable_content().display_iter {
        if current != Some(indexed.point.line) {
            current = Some(indexed.point.line);
            rows.push(String::new());
        }
        if indexed.cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
            continue;
        }
        let c = indexed.cell.c;
        rows.last_mut()
            .expect("a row")
            .push(if c == '\0' || c == '\t' { ' ' } else { c });
    }
    let mut lines: Vec<&str> = rows.iter().map(|r| r.trim_end()).collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

fn active(cx: &App) -> Option<Entity<TerminalInstance>> {
    let t = cx.try_global::<Terminals>()?;
    t.active.and_then(|ix| t.list.get(ix).cloned())
}

/// A new terminal in `cwd` (the open folder when None) that runs `command` (the web build's `newTerminal(_, cwd,
/// line)`): the Debug page's scripts run this way, in the terminal the user sees and can type into.
pub fn run_in_new_terminal(cwd: Option<PathBuf>, command: &str, window: &mut Window, cx: &mut App) {
    open_terminal(None, cwd, window, cx);
    if let Some(term) = active(cx) {
        term.read(cx).write(format!("{command}\r").into_bytes());
    }
}

fn new_terminal(profile: Option<Profile>, window: &mut Window, cx: &mut App) {
    let cwd = super::files::folder(cx);
    open_terminal(profile, cwd, window, cx);
}

fn open_terminal(
    profile: Option<Profile>,
    cwd: Option<PathBuf>,
    window: &mut Window,
    cx: &mut App,
) {
    // terminal.integrated.defaultProfile.windows names the default; empty is the first one found.
    let preferred = crate::platform::configuration::get_string(
        cx,
        "terminal.integrated.defaultProfile.windows",
    );
    let all = profiles();
    let fallback = all
        .iter()
        .find(|p| !preferred.is_empty() && p.name.eq_ignore_ascii_case(&preferred))
        .or(all.first())
        .cloned();
    let Some(profile) = profile.or(fallback) else {
        output::log(cx, "[error] No shell found for the terminal.");
        return;
    };
    let id = {
        let t = cx.default_global::<Terminals>();
        t.next_id += 1;
        t.next_id
    };
    let started = match start(id, &profile, cwd) {
        Ok(started) => started,
        Err(e) => {
            output::log(cx, format!("[error] Could not start {}: {e}", profile.name));
            return;
        }
    };
    let instance = cx.new(|cx| TerminalInstance::new(id, profile.name, started, cx));
    let t = cx.default_global::<Terminals>();
    t.list.push(instance.clone());
    t.active = Some(t.list.len() - 1);
    workbench::update(cx, |wb, cx| wb.show_panel_container("terminal", cx));
    let focus = instance.read(cx).focus.clone();
    window.defer(cx, move |window, cx| focus.focus(window, cx));
}

fn kill_active(cx: &mut App) {
    let t = cx.default_global::<Terminals>();
    if let Some(ix) = t.active {
        let instance = t.list.remove(ix);
        t.active = if t.list.is_empty() {
            None
        } else {
            Some(ix.min(t.list.len() - 1))
        };
        let _ = instance.read(cx).pty.send(Msg::Shutdown);
    }
    cx.refresh_windows();
}

fn render_panel(window: &mut Window, cx: &mut App) -> AnyElement {
    // Drop exited shells, as VS Code closes a terminal whose shell exited.
    let exited: Vec<usize> = cx
        .try_global::<Terminals>()
        .map(|t| {
            t.list
                .iter()
                .enumerate()
                .filter(|(_, e)| e.read(cx).exited)
                .map(|(i, _)| i)
                .collect()
        })
        .unwrap_or_default();
    if !exited.is_empty() {
        let t = cx.default_global::<Terminals>();
        for ix in exited.into_iter().rev() {
            t.list.remove(ix);
        }
        t.active = if t.list.is_empty() {
            None
        } else {
            Some(t.active.unwrap_or(0).min(t.list.len() - 1))
        };
    }
    let Some(active) = active(cx) else {
        return div()
            .px(px(20.))
            .py(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .text_color(theme::description_foreground())
                    .child("No terminal is open."),
            )
            .child(div().w(px(160.)).child(
                parts::primary_button("terminal-new", "New Terminal").on_click(|_, window, cx| {
                    commands::execute("workbench.action.terminal.new", window, cx)
                }),
            ))
            .into_any_element();
    };
    let _ = window;
    let list: Vec<(usize, SharedString, bool)> = cx
        .try_global::<Terminals>()
        .map(|t| {
            t.list
                .iter()
                .enumerate()
                .map(|(i, e)| (i, e.read(cx).title.clone(), t.active == Some(i)))
                .collect()
        })
        .unwrap_or_default();
    let tabs = (list.len() > 1).then(|| {
        div()
            .w(px(180.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme::panel_border())
            .children(list.into_iter().map(|(ix, title, is_active)| {
                parts::list_row(("terminal-tab", ix), is_active, false)
                    .pl(px(10.))
                    .child(icon16(icons::TERMINAL))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(title),
                    )
                    .on_click(move |_, window, cx| {
                        let t = cx.default_global::<Terminals>();
                        t.active = Some(ix);
                        if let Some(e) = t.list.get(ix).cloned() {
                            let focus = e.read(cx).focus.clone();
                            focus.focus(window, cx);
                        }
                        cx.refresh_windows();
                    })
            }))
    });
    div()
        .size_full()
        .flex()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .pl(px(20.))
                .pt(px(4.))
                .child(active),
        )
        .children(tabs)
        .into_any_element()
}

pub fn activate(cx: &mut App) {
    contributions::register_view_container(
        cx,
        ViewContainer {
            id: "terminal",
            title: "Terminal",
            icon: icons::TERMINAL,
            location: Location::Panel,
            order: 20,
        },
    );
    contributions::register_view(
        cx,
        View::new("terminal", "terminal", "Terminal", render_panel)
            .action("workbench.action.terminal.new", icons::ADD, "New Terminal")
            .action(
                "workbench.action.terminal.kill",
                icons::TRASH,
                "Kill Terminal",
            ),
    );
    let has_terminal = |cx: &App| active(cx).is_some();
    commands::register(
        cx,
        Command::new(
            "workbench.action.terminal.new",
            "Create New Terminal",
            |window, cx| new_terminal(None, window, cx),
        )
        .category("Terminal"),
    );
    commands::register(
        cx,
        Command::with_arg(
            "workbench.action.terminal.sendSequence",
            "Send Text to the Terminal",
            |arg, window, cx| {
                // As VS Code's: the text goes to the active terminal (a new one when there is none), \r to run it.
                let Some(text) = arg.map(|a| a.to_string()) else {
                    return;
                };
                if active(cx).is_none() {
                    new_terminal(None, window, cx);
                }
                if let Some(t) = active(cx) {
                    t.read(cx).write(text.into_bytes());
                }
                crate::workbench::update(cx, |wb, cx| wb.show_panel_container("terminal", cx));
            },
        )
        .category("Terminal")
        .hidden(),
    );
    commands::register(
        cx,
        Command::with_arg(
            "workbench.action.terminal.newWithProfile",
            "Create New Terminal (With Profile)",
            |arg, window, cx| match arg {
                Some(name) => {
                    let profile = profiles().into_iter().find(|p| p.name == name.as_ref());
                    new_terminal(profile, window, cx);
                }
                None => {
                    use crate::{
                        platform::commands::RunCommand,
                        workbench::quick_input::{self, QuickPickItem},
                    };
                    let items = profiles()
                        .into_iter()
                        .map(|p| QuickPickItem {
                            label: p.name.into(),
                            keys: None,
                            keywords: vec![],
                            run: RunCommand::with_arg(
                                "workbench.action.terminal.newWithProfile",
                                p.name,
                            ),
                        })
                        .collect();
                    quick_input::show("Select the terminal profile to create", items, window, cx);
                }
            },
        )
        .category("Terminal"),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.terminal.kill",
            "Kill the Active Terminal Instance",
            |_, cx| kill_active(cx),
        )
        .category("Terminal")
        .enabled(has_terminal),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.terminal.askClaude",
            "Ask Claude About Terminal Output",
            |window, cx| {
                let Some(t) = active(cx) else { return };
                let text = screen_text(t.read(cx));
                if text.trim().is_empty() {
                    return;
                }
                let prompt = format!(
                    "Here is what my terminal shows. Explain what happened, and if something failed, why and how to fix it.\n\n```text\n{text}\n```"
                );
                commands::execute_with(
                    "workbench.action.chat.open",
                    Some(prompt.into()),
                    window,
                    cx,
                );
            },
        )
        .category("Terminal")
        .enabled(has_terminal),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.terminal.copySelection",
            "Copy Selection",
            |_, cx| {
                if let Some(t) = active(cx) {
                    t.update(cx, |t, cx| t.copy(cx));
                }
            },
        )
        .category("Terminal")
        .enabled(|cx| active(cx).is_some_and(|t| t.read(cx).selected().is_some())),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.terminal.paste",
            "Paste into Active Terminal",
            |_, cx| {
                if let Some(t) = active(cx) {
                    t.update(cx, |t, cx| t.paste(cx));
                }
            },
        )
        .category("Terminal")
        .enabled(has_terminal),
    );
    commands::register(
        cx,
        Command::new("workbench.action.terminal.clear", "Clear", |_, cx| {
            if let Some(t) = active(cx) {
                t.update(cx, |t, cx| {
                    t.clear();
                    cx.notify();
                });
            }
        })
        .category("Terminal")
        .enabled(has_terminal),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.terminal.toggleTerminal",
            "Toggle Terminal",
            |window, cx| {
                let showing = workbench::read(cx, |wb, _| {
                    wb.panel_visible && wb.panel_container == "terminal"
                })
                .unwrap_or(false);
                if showing {
                    workbench::update(cx, |wb, cx| {
                        wb.panel_visible = false;
                        wb.save_layout();
                        cx.notify();
                    });
                } else if let Some(t) = active(cx) {
                    workbench::update(cx, |wb, cx| wb.show_panel_container("terminal", cx));
                    let focus = t.read(cx).focus.clone();
                    window.defer(cx, move |window, cx| focus.focus(window, cx));
                } else {
                    new_terminal(None, window, cx);
                }
            },
        )
        .category("View"),
    );
    keybindings::register(cx, "ctrl+`", "workbench.action.terminal.toggleTerminal");
    keybindings::register(cx, "ctrl+shift+`", "workbench.action.terminal.new");
    menus::register(
        cx,
        MenuEntry::new("terminal", "1_create", 1., "workbench.action.terminal.new")
            .title("New Terminal"),
    );
    menus::register(
        cx,
        MenuEntry::new(
            "terminal",
            "1_create",
            2.,
            "workbench.action.terminal.newWithProfile",
        )
        .title("New Terminal With Profile..."),
    );
    menus::register(
        cx,
        MenuEntry::new(
            "terminal",
            "4_ai",
            1.,
            "workbench.action.terminal.askClaude",
        ),
    );
    menus::register(
        cx,
        MenuEntry::new("terminal", "3_manage", 1., "workbench.action.terminal.kill")
            .title("Kill Terminal"),
    );
    menus::register(
        cx,
        MenuEntry::new(
            "terminal",
            "3_manage",
            2.,
            "workbench.action.terminal.clear",
        )
        .title("Clear Terminal"),
    );
    menus::register(
        cx,
        MenuEntry::new(
            "view",
            "1_views_panel",
            20.,
            "workbench.action.terminal.toggleTerminal",
        )
        .title("Terminal"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_cell_under_the_mouse() {
        let at = |x, y, offset| {
            let (p, side) = cell_at(x, y, (80, 24), offset);
            (p.line.0, p.column.0, side == Side::Right)
        };
        assert_eq!(at(3.2, 1.9, 0), (1, 3, false));
        assert_eq!(at(3.6, 1.9, 10), (-9, 3, true));
        // Outside: the nearest cell.
        assert_eq!(at(-5., -1., 0), (0, 0, false));
        assert_eq!(at(200., 99., 0), (23, 79, true));
    }
}
