//! Find in Files (`workbench.view.search`): the open folder's files searched in the background as you type, with
//! ripgrep's file walker, so what .gitignore leaves out is left out here too. The results are shown by file; a click
//! opens the file at the match.

use std::{
    collections::HashSet,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{
    AnyElement, App, AppContext, AsyncApp, ClickEvent, Context, Entity, Global, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Task, Window,
    component::Sizable,
    component::input::{Input, InputEvent, InputState},
    div,
    prelude::FluentBuilder,
    px, rgba, uniform_list,
};
use regex::{Regex, RegexBuilder};

use super::{explorer, files};
use crate::{
    base::icons::{self, Glyph, icon16},
    platform::{
        commands::{self, Command},
        contributions::{self, Location, View, ViewContainer},
        keybindings,
        menus::{self, MenuEntry},
    },
    theme,
    workbench::{self, parts},
};

/// Matches shown at most, as VS Code's `search.maxResults`.
const MOST: usize = 20_000;
/// Larger files are data, not text anyone reads.
const LARGEST: u64 = 8 << 20;
/// Threads that read files.
const THREADS: usize = 4;
/// How long typing must rest before it searches.
const REST: Duration = Duration::from_millis(300);
/// Characters of a line shown before a match and in all.
const BEFORE: usize = 24;
const SHOWN: usize = 240;

/// A match on a line: where it is in the file, and the line's text around it.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    /// From 0.
    line: u32,
    column: u32,
    text: SharedString,
    /// The match in `text`.
    at: Range<usize>,
}

struct FileMatches {
    path: PathBuf,
    name: SharedString,
    folder: SharedString,
    matches: Vec<Match>,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub struct Options {
    case: bool,
    word: bool,
    regex: bool,
}

fn expression(query: &str, options: Options) -> Result<Regex, String> {
    let mut pattern = if options.regex {
        query.to_owned()
    } else {
        regex::escape(query)
    };
    if options.word {
        // Not \b: a query that starts or ends with a sign has no word there to end.
        pattern = format!(r"\b{{start-half}}(?:{pattern})\b{{end-half}}");
    }
    RegexBuilder::new(&pattern)
        .case_insensitive(!options.case)
        .build()
        .map_err(|e| match e {
            regex::Error::Syntax(text) => {
                // The last line says what is wrong; those before it draw where.
                let what = text.lines().last().unwrap_or_default();
                what.trim_start_matches("error: ").to_owned()
            }
            e => e.to_string(),
        })
}

/// The byte at or before `at` that starts a character.
fn floor(text: &str, at: usize) -> usize {
    (0..=at.min(text.len()))
        .rev()
        .find(|i| text.is_char_boundary(*i))
        .unwrap_or(0)
}

/// The matches in a file's text, `most` at most.
fn matches_in(text: &str, query: &Regex, most: usize) -> Vec<Match> {
    let mut found = Vec::new();
    if !query.is_match(text) {
        return found;
    }
    for (number, line) in text.lines().enumerate() {
        for m in query.find_iter(line).filter(|m| !m.is_empty()) {
            if found.len() >= most {
                return found;
            }
            let indent = line.len() - line.trim_start().len();
            // A match far along the line is shown with a little of what is before it.
            let start = if m.start() < indent {
                m.start()
            } else {
                floor(line, m.start().saturating_sub(BEFORE).max(indent))
            };
            let start = if start <= indent + BEFORE && m.start() >= indent {
                indent
            } else {
                start
            };
            let end = floor(line, start + SHOWN);
            let cut = if start > indent { "…" } else { "" };
            let from = m.start() - start + cut.len();
            let shown = format!("{cut}{}", &line[start..end]);
            found.push(Match {
                line: number as u32,
                column: line[..m.start()].chars().count() as u32,
                at: from.min(shown.len())..(from + m.len()).min(shown.len()),
                text: shown.into(),
            });
        }
    }
    found
}

/// Searches the files under `root` on a few threads, sending those with matches as they are found. Ends when the
/// receiver is gone, `stop` is set, or there are [`MOST`] matches.
fn search(
    root: &Path,
    excluded: Vec<String>,
    query: Regex,
    stop: Arc<AtomicBool>,
    found: mpsc::UnboundedSender<FileMatches>,
) {
    let count = Arc::new(AtomicUsize::new(0));
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .require_git(false)
        .max_filesize(Some(LARGEST))
        .threads(THREADS)
        .filter_entry(move |e| !explorer::is_excluded(&e.file_name().to_string_lossy(), &excluded))
        .build_parallel();
    walker.run(|| {
        let (query, stop, found, count) =
            (query.clone(), stop.clone(), found.clone(), count.clone());
        Box::new(move |entry| {
            if stop.load(Ordering::Relaxed) || found.is_closed() {
                return ignore::WalkState::Quit;
            }
            let Some(entry) = entry
                .ok()
                .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
            else {
                return ignore::WalkState::Continue;
            };
            let Ok(bytes) = std::fs::read(entry.path()) else {
                return ignore::WalkState::Continue;
            };
            // As git and ripgrep: a zero byte near the start is no text.
            if bytes[..bytes.len().min(8000)].contains(&0) {
                return ignore::WalkState::Continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
            let left = MOST.saturating_sub(count.load(Ordering::Relaxed));
            let matches = matches_in(text, &query, left);
            if matches.is_empty() {
                return ignore::WalkState::Continue;
            }
            let all = count.fetch_add(matches.len(), Ordering::Relaxed) + matches.len();
            let path = entry.into_path();
            let folder = path
                .parent()
                .and_then(|p| p.strip_prefix(root).ok())
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let _ = found.unbounded_send(FileMatches {
                name: name.into_owned().into(),
                folder: folder.into(),
                matches,
                path,
            });
            if all >= MOST {
                stop.store(true, Ordering::Relaxed);
                return ignore::WalkState::Quit;
            }
            ignore::WalkState::Continue
        })
    });
}

// ── The view ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
enum Row {
    File(usize),
    Match(usize, usize),
}

/// Stops the search's threads when a newer search takes its place.
struct Stop(Arc<AtomicBool>);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

pub struct SearchView {
    query: Entity<InputState>,
    options: Options,
    results: Vec<FileMatches>,
    collapsed: HashSet<PathBuf>,
    rows: Vec<Row>,
    selected: Option<usize>,
    /// What the results are, or what is wrong.
    message: String,
    searching: Option<(Stop, Task<()>)>,
    resting: Option<Task<()>>,
    /// The folder and query searched last, so the same is not searched twice.
    last: Option<(PathBuf, String, Options)>,
}

struct Shown(Entity<SearchView>);

impl Global for Shown {}

fn view(window: &mut Window, cx: &mut App) -> Entity<SearchView> {
    if let Some(v) = cx.try_global::<Shown>() {
        return v.0.clone();
    }
    let v = cx.new(|cx| SearchView::new(window, cx));
    cx.set_global(Shown(v.clone()));
    v
}

impl SearchView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        cx.subscribe(&query, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.resting = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(REST).await;
                    let _ = this.update(cx, |this, cx| this.search(false, cx));
                }));
            }
            // Again, even for the same text: the files may have changed.
            InputEvent::PressEnter { .. } => this.search(true, cx),
            _ => {}
        })
        .detach();
        Self {
            query,
            options: Options::default(),
            results: Vec::new(),
            collapsed: HashSet::new(),
            rows: Vec::new(),
            selected: None,
            message: String::new(),
            searching: None,
            resting: None,
            last: None,
        }
    }

    fn clear(&mut self) {
        self.searching = None;
        self.results.clear();
        self.rows.clear();
        self.collapsed.clear();
        self.selected = None;
        self.message.clear();
    }

    fn search(&mut self, again: bool, cx: &mut Context<Self>) {
        self.resting = None;
        let query = self.query.read(cx).value().to_string();
        let Some(root) = files::folder(cx) else {
            return;
        };
        let this_search = Some((root.clone(), query.clone(), self.options));
        if !again && self.last == this_search {
            return;
        }
        self.last = this_search;
        self.clear();
        cx.notify();
        if query.is_empty() {
            return;
        }
        let query = match expression(&query, self.options) {
            Ok(query) => query,
            Err(e) => {
                self.message = e;
                return;
            }
        };
        self.message = "Searching…".into();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, mut rx) = mpsc::unbounded();
        let excluded = explorer::excluded_names(cx);
        let work = cx.background_executor().spawn({
            let stop = stop.clone();
            async move { search(&root, excluded, query, stop, tx) }
        });
        let task = cx.spawn(async move |this, cx: &mut AsyncApp| {
            while let Some(first) = rx.next().await {
                let mut some = vec![first];
                while let Ok(more) = rx.try_recv() {
                    some.push(more);
                }
                if this.update(cx, |this, cx| this.add(some, cx)).is_err() {
                    return;
                }
                // The window is drawn a few times a second meanwhile, not for every file.
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
            }
            work.await;
            let _ = this.update(cx, |this, cx| {
                this.searching = None;
                this.message = this.summary();
                cx.notify();
            });
        });
        self.searching = Some((Stop(stop), task));
    }

    fn add(&mut self, some: Vec<FileMatches>, cx: &mut Context<Self>) {
        for f in some {
            let at = self.results.partition_point(|r| r.path < f.path);
            self.results.insert(at, f);
        }
        self.selected = None;
        self.list();
        cx.notify();
    }

    fn summary(&self) -> String {
        let count: usize = self.results.iter().map(|f| f.matches.len()).sum();
        let s = |n: usize| if n == 1 { "" } else { "s" };
        let files = self.results.len();
        match count {
            0 => "No results found.".into(),
            // Threads that were at it together can find a few more.
            n if n >= MOST => format!("The first {n} results in {files} files. Be more specific."),
            n => format!("{n} result{} in {files} file{}", s(n), s(files)),
        }
    }

    /// The rows shown: each file, and its matches while it is open.
    fn list(&mut self) {
        self.rows.clear();
        for (f, file) in self.results.iter().enumerate() {
            self.rows.push(Row::File(f));
            if !self.collapsed.contains(&file.path) {
                self.rows
                    .extend((0..file.matches.len()).map(|m| Row::Match(f, m)));
            }
        }
    }

    fn click(
        &mut self,
        ix: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.rows.get(ix) {
            Some(Row::File(f)) => {
                let path = self.results[*f].path.clone();
                if !self.collapsed.remove(&path) {
                    self.collapsed.insert(path);
                }
                self.selected = None;
                self.list();
            }
            Some(Row::Match(f, m)) => {
                self.selected = Some(ix);
                let file = &self.results[*f];
                let (path, m) = (file.path.clone(), file.matches[*m].clone());
                let pinned = event.click_count() >= 2;
                window.defer(cx, move |window, cx| {
                    files::open_at(&path, m.line, m.column, pinned, window, cx)
                });
            }
            None => {}
        }
        cx.notify();
    }

    fn option(
        &self,
        id: &'static str,
        glyph: Glyph,
        title: &'static str,
        on: bool,
        change: fn(&mut Options),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        parts::action_button(id, glyph)
            .when(on, |d| d.bg(theme::list_active_selection()))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(title).build(window, cx)
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                change(&mut this.options);
                this.search(false, cx);
                cx.notify();
            }))
    }

    fn row(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix) else {
            return div().into_any_element();
        };
        let selected = self.selected == Some(ix);
        let base = parts::list_row(("search-row", ix), selected, selected)
            .on_click(cx.listener(move |this, e, window, cx| this.click(ix, e, window, cx)));
        match *row {
            Row::File(f) => {
                let file = &self.results[f];
                let open = !self.collapsed.contains(&file.path);
                base.pl(px(4.))
                    .gap(px(4.))
                    .child(icon16(if open {
                        icons::CHEVRON_DOWN
                    } else {
                        icons::CHEVRON_RIGHT
                    }))
                    .child(icon16(icons::FILE))
                    .child(div().flex_none().child(file.name.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(theme::description_foreground())
                            .child(file.folder.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .mr(px(8.))
                            .text_size(px(11.))
                            .text_color(theme::description_foreground())
                            .child(file.matches.len().to_string()),
                    )
                    .into_any_element()
            }
            Row::Match(f, m) => {
                let m = &self.results[f].matches[m];
                let part = |r: Range<usize>| SharedString::from(m.text[r].to_owned());
                base.pl(px(28.))
                    .gap_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(div().flex_none().child(part(0..m.at.start)))
                    .child(
                        div()
                            .flex_none()
                            // editor.findMatchHighlightBackground
                            .bg(rgba(0xea5c0055))
                            .child(part(m.at.clone())),
                    )
                    .child(div().flex_none().child(part(m.at.end..m.text.len())))
                    .into_any_element()
            }
        }
    }
}

impl Render for SearchView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let o = self.options;
        let input = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(2.))
            .px(px(12.))
            .py(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(&self.query).small()),
            )
            .child(self.option(
                "search-case",
                icons::CASE_SENSITIVE,
                "Match Case",
                o.case,
                |o| o.case = !o.case,
                cx,
            ))
            .child(self.option(
                "search-word",
                icons::WHOLE_WORD,
                "Match Whole Word",
                o.word,
                |o| o.word = !o.word,
                cx,
            ))
            .child(self.option(
                "search-regex",
                icons::REGEX,
                "Use Regular Expression",
                o.regex,
                |o| o.regex = !o.regex,
                cx,
            ));
        let message = if files::folder(cx).is_none() {
            "Open a folder to search its files.".to_owned()
        } else {
            self.message.clone()
        };
        let list = uniform_list(
            "search-results",
            self.rows.len(),
            cx.processor(|this, range: Range<usize>, _, cx| {
                range.map(|ix| this.row(ix, cx)).collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .min_h_0();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(input)
            .when(!message.is_empty(), |d| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(12.))
                        .pb(px(6.))
                        .text_size(px(12.))
                        .text_color(theme::description_foreground())
                        .child(message),
                )
            })
            .child(list)
    }
}

/// Shows the Search view with what is selected in the editor, if it is on one line, ready to type over.
fn find_in_files(window: &mut Window, cx: &mut App) {
    let selected = files::active_text_editor(cx)
        .map(|e| e.read(cx).state.read(cx).selected_value().to_string())
        .filter(|t| !t.is_empty() && !t.contains('\n'));
    workbench::update(cx, |wb, cx| wb.show_sidebar_container("search", cx));
    let query = view(window, cx).read(cx).query.clone();
    window.defer(cx, move |window, cx| {
        query.update(cx, |s, cx| {
            if let Some(text) = selected {
                s.set_value(text, window, cx);
            }
            let end = s.value().len();
            s.set_selected_range(0..end, cx);
            s.focus(window, cx);
        });
        view(window, cx).update(cx, |v, cx| v.search(false, cx));
    });
}

pub fn activate(cx: &mut App) {
    contributions::register_view_container(
        cx,
        ViewContainer {
            id: "search",
            title: "Search",
            icon: icons::SEARCH,
            location: Location::Sidebar,
            order: 1,
        },
    );
    contributions::register_view(
        cx,
        View::new("workbench.view.search", "search", "Search", |window, cx| {
            view(window, cx).into_any_element()
        })
        .action(
            "search.action.clearSearchResults",
            icons::CLEAR_ALL,
            "Clear Search Results",
        ),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.findInFiles",
            "Find in Files",
            find_in_files,
        )
        .category("Search"),
    );
    commands::register(
        cx,
        Command::new(
            "search.action.clearSearchResults",
            "Clear Search Results",
            |window, cx| {
                view(window, cx).update(cx, |v, cx| {
                    v.query.update(cx, |s, cx| s.set_value("", window, cx));
                    v.last = None;
                    v.clear();
                    cx.notify();
                })
            },
        )
        .category("Search"),
    );
    keybindings::register(cx, "ctrl+shift+f", "workbench.action.findInFiles");
    menus::register(
        cx,
        MenuEntry::new("edit", "4_find_global", 1., "workbench.action.findInFiles"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str, query: &str, options: Options) -> Vec<(u32, u32, String)> {
        matches_in(text, &expression(query, options).unwrap(), 100)
            .into_iter()
            .map(|m| (m.line, m.column, m.text[m.at].to_owned()))
            .collect()
    }

    #[test]
    fn finds_text_words_and_expressions() {
        let text = "Health = 5;\r\n  health_max (é health)\n";
        let of = |case, word, regex| Options { case, word, regex };
        let hit = |l, c, t: &str| (l, c, t.to_owned());
        assert_eq!(
            all(text, "health", of(false, false, false)),
            [
                hit(0, 0, "Health"),
                hit(1, 2, "health"),
                hit(1, 16, "health")
            ]
        );
        assert_eq!(
            all(text, "health", of(true, true, false)),
            [hit(1, 16, "health")]
        );
        assert_eq!(
            all(text, "= 5;", of(false, true, false)),
            [hit(0, 7, "= 5;")]
        );
        assert_eq!(all(text, r"\w+ =", of(false, false, true)).len(), 1);
        assert!(all(text, r"\w+ =", of(false, false, false)).is_empty());
        assert!(expression("(", of(false, false, true)).is_err());
        assert!(all(text, "z*", of(false, false, true)).is_empty());
    }

    #[test]
    fn shows_a_long_line_around_its_match() {
        let line = format!("    {}needle{}", "é".repeat(500), "b".repeat(5000));
        let m = matches_in(&line, &expression("needle", Options::default()).unwrap(), 9);
        assert_eq!(&m[0].text[m[0].at.clone()], "needle");
        assert!(m[0].text.starts_with("…é") && m[0].text.len() <= SHOWN + 3);
        assert_eq!(m[0].column, 504);
        // One longer than what is shown is cut, not left out.
        let m = matches_in(
            &line,
            &expression(
                "needleb+",
                Options {
                    regex: true,
                    ..Default::default()
                },
            )
            .unwrap(),
            9,
        );
        assert_eq!(m[0].at.end, m[0].text.len());
    }

    #[test]
    fn searches_a_folder_without_what_is_left_out() {
        let dir = std::env::temp_dir().join(format!("cds-search-{}", std::process::id()));
        for d in ["src", "target", "node_modules"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        for (file, bytes) in [
            (".gitignore", &b"/target\n"[..]),
            ("src/a.c", b"find me\nfind me"),
            ("target/b.c", b"find me"),
            ("node_modules/c.c", b"find me"),
            ("data.bin", b"find me\0"),
            (".env", b"find me"),
        ] {
            std::fs::write(dir.join(file), bytes).unwrap();
        }
        let (tx, rx) = mpsc::unbounded();
        let query = expression("find me", Options::default()).unwrap();
        search(
            &dir,
            vec!["node_modules".into()],
            query,
            Default::default(),
            tx,
        );
        let mut found: Vec<_> = futures::executor::block_on_stream(rx)
            .map(|f| (f.name.to_string(), f.folder.to_string(), f.matches.len()))
            .collect();
        found.sort();
        assert_eq!(
            found,
            [
                (".env".to_owned(), String::new(), 1),
                ("a.c".to_owned(), "src".to_owned(), 2)
            ]
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
