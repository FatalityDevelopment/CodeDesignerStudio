//! The games started last, newest first: what each was started with (a launch configuration and the files picked for
//! it, or a console workspace), and its title, serial and console once the emulator told them. Run › Start Recent
//! Game… and the Welcome page start one again. Kept per user.

use std::path::{Path, PathBuf};

use gpui_kit::{
    AnyElement, App, Global, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, component::tooltip::Tooltip, div,
    prelude::FluentBuilder, px,
};
use serde_json::{Value, json};

use super::{
    game_art::{self, Cover, Game},
    launch::{self, LaunchConfig},
    run_info, snapshots, target, workspace,
};
use crate::{
    base::{
        gone,
        icons::{self, icon},
        storage,
    },
    contrib::packs,
    platform::{
        commands::{self, Command, RunCommand},
        menus::{self, MenuEntry},
        notifications,
    },
    theme,
    workbench::quick_input::{self, QuickPickItem},
};

const KEY: &str = "console.recentGames";
const MOST: usize = 20;
const START_FILE: &str = "console.startGame";
const START: &str = "console.startRecentGame";
const REMOVE: &str = "console.removeRecentGame";
const CLEAR: &str = "console.clearRecentGames";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RecentGame {
    /// The console's id ("ps2"); empty until it is known.
    pub console: String,
    /// The launch configuration's name, or the workspace's.
    pub configuration: String,
    /// The console workspace it was started from; empty for a launch configuration.
    pub workspace: String,
    /// The game's file; empty when the configuration names it itself and the emulator did not say.
    pub file: String,
    /// The files picked for the configuration, by what it asked for.
    pub answers: Vec<(String, String)>,
    pub title: String,
    pub serial: String,
    /// Milliseconds since 1970.
    pub when: u64,
}

impl RecentGame {
    /// What makes it the same game started again. The configuration is no part of it: a game started another way
    /// is still one entry, which starts the way it did last.
    fn key(&self) -> String {
        let plain = |p: &str| p.to_lowercase().replace('/', "\\");
        if self.file.is_empty() && self.workspace.is_empty() {
            return format!("{}|{}", self.configuration, self.serial);
        }
        format!("{}|{}", plain(&self.workspace), plain(&self.file))
    }

    pub fn name(&self) -> String {
        if !self.title.is_empty() {
            return self.title.clone();
        }
        let stem = Path::new(&self.file)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        [stem, self.serial.clone(), self.configuration.clone()]
            .into_iter()
            .find(|t| !t.is_empty())
            .unwrap_or_default()
    }

    fn paths(&self) -> Vec<PathBuf> {
        [&self.file, &self.workspace]
            .into_iter()
            // A workspace may name its game by a placeholder, which is no path to look for.
            .filter(|p| !p.is_empty() && !p.contains("${"))
            .map(PathBuf::from)
            .collect()
    }

    /// The file or workspace that was not there when last looked for.
    fn gone(&self, cx: &App) -> Option<PathBuf> {
        self.paths().into_iter().find(|p| gone::is_gone(cx, p))
    }

    fn art(&self) -> Game {
        Game {
            system: self.console.clone(),
            serial: self.serial.clone(),
            title: self.title.clone(),
            file: self.file.clone(),
        }
    }
}

fn parse(v: &Value) -> Option<RecentGame> {
    let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let game = RecentGame {
        console: s("console"),
        configuration: s("configuration"),
        workspace: s("workspace"),
        file: s("file"),
        answers: v["answers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
            .collect(),
        title: s("title"),
        serial: s("serial"),
        when: v["when"].as_u64().unwrap_or(0),
    };
    (!game.configuration.is_empty() || !game.workspace.is_empty()).then_some(game)
}

fn to_json(g: &RecentGame) -> Value {
    let answers: serde_json::Map<String, Value> = g
        .answers
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    json!({
        "console": g.console, "configuration": g.configuration, "workspace": g.workspace, "file": g.file,
        "answers": answers, "title": g.title, "serial": g.serial, "when": g.when,
    })
}

/// Puts `game` first in `list`, in place of the entry it is. What only that one knew (a title from the last time the
/// game ran) is kept.
fn put_first(list: &mut Vec<RecentGame>, mut game: RecentGame) {
    let key = game.key();
    if let Some(i) = list.iter().position(|g| g.key() == key) {
        let old = list.remove(i);
        for (new, old) in [
            (&mut game.title, old.title),
            (&mut game.serial, old.serial),
            (&mut game.console, old.console),
        ] {
            if new.is_empty() {
                *new = old;
            }
        }
    }
    list.insert(0, game);
    list.truncate(MOST);
}

pub fn list() -> Vec<RecentGame> {
    storage::get(KEY)
        .as_ref()
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(parse).collect())
        .unwrap_or_default()
}

pub fn any() -> bool {
    !list().is_empty()
}

fn save(list: &[RecentGame], cx: &mut App) {
    storage::set(KEY, list.iter().map(to_json).collect::<Vec<_>>());
    cx.refresh_windows();
}

// ── What is running now ──────────────────────────────────────────────────────

/// The game being started: the emulator says later what it is.
#[derive(Default)]
struct Starting(Option<RecentGame>);

impl Global for Starting {}

/// A launch begins: `picked` are the files chosen for it, `workspace` the console workspace it is of. A start with
/// no game (the BIOS alone) joins the list only if the emulator reports one.
pub fn launched(
    configuration: &str,
    picked: &[(String, String)],
    workspace: Option<&Path>,
    cx: &mut App,
) {
    let mut game = RecentGame {
        configuration: configuration.to_owned(),
        answers: picked.to_vec(),
        file: picked.last().map(|(_, f)| f.clone()).unwrap_or_default(),
        when: snapshots::now_ms(),
        ..Default::default()
    };
    match workspace {
        Some(path) => {
            game.workspace = path.display().to_string();
            if let Some((_, w)) = workspace::active(cx).filter(|(p, _)| p == path) {
                game.console = w.console();
                game.file = w
                    .game()
                    .map(|g| workspace::from_workspace_path(path, &g))
                    .unwrap_or_default();
            }
        }
        None => game.console = console_of(configuration, cx),
    }
    if !game.file.is_empty() {
        let mut list = list();
        put_first(&mut list, game.clone());
        save(&list, cx);
    }
    cx.set_global(Starting(Some(game)));
}

/// The console whose pack has a launch configuration of this name.
fn console_of(configuration: &str, cx: &App) -> String {
    packs::active(cx)
        .iter()
        .find(|p| {
            p.manifest["contributes"]["launchConfigurations"]
                .as_array()
                .is_some_and(|l| l.iter().any(|c| c["name"].as_str() == Some(configuration)))
        })
        .map(|p| p.console_id.clone())
        .unwrap_or_default()
}

/// The emulator described its game: the entry of the launch it came from learns the title, serial and console.
pub fn follow_game(cx: &mut App) {
    if !target::console(cx).is_some_and(|c| c.launched) {
        return;
    }
    let Some(found) = run_info::loaded_game(cx) else {
        return;
    };
    let Some(mut game) = cx.try_global::<Starting>().and_then(|s| s.0.clone()) else {
        return;
    };
    game.console = found.system;
    // An emulator that knows no title gives the serial for one: the file's name says more.
    if found.title != found.serial {
        game.title = found.title;
    }
    game.serial = found.serial;
    if game.file.is_empty() {
        game.file = found.file;
    }
    // Told once: a disc put in later is another game, not this file's.
    cx.set_global(Starting(None));
    let mut list = list();
    put_first(&mut list, game);
    save(&list, cx);
}

// ── Starting one again ───────────────────────────────────────────────────────

fn find(key: &str) -> Option<RecentGame> {
    list().into_iter().find(|g| g.key() == key)
}

fn remove(key: &str, cx: &mut App) {
    let mut list = list();
    list.retain(|g| g.key() != key);
    save(&list, cx);
}

/// Starts a game the way it was started last, unless its file is gone.
fn start(key: String, window: &mut Window, cx: &mut App) {
    let Some(game) = find(&key) else { return };
    let paths = game.paths();
    let missing = cx
        .background_executor()
        .spawn(async move { paths.into_iter().find(|p| !p.exists()) });
    window
        .spawn(cx, async move |cx| {
            let missing = missing.await;
            let _ = cx.update(|window, cx| match missing {
                Some(path) => {
                    let text = format!(
                        "{} was not started: {} is not there any more.",
                        game.name(),
                        path.display()
                    );
                    notifications::with_action(cx, text, "Remove from Recent", move |_, cx| {
                        remove(&key, cx)
                    });
                }
                None => start_now(game, window, cx),
            });
        })
        .detach();
}

fn start_now(game: RecentGame, window: &mut Window, cx: &mut App) {
    super::show_run(cx);
    if !game.workspace.is_empty() {
        workspace::start(Path::new(&game.workspace), window, cx);
        return;
    }
    let configuration = launch::configurations(cx)
        .into_iter()
        .find(|c| c.name == game.configuration);
    match configuration {
        Some(c) => launch::start_with_files(c, game.answers, window, cx),
        None => notifications::info(
            cx,
            format!(
                "{} was started with \"{}\", which is no longer among the launch configurations: start it with Start Emulator….",
                game.name(),
                game.configuration
            ),
        ),
    }
}

// ── Showing them ─────────────────────────────────────────────────────────────

/// "just now", "5 minutes ago", "yesterday", then the date.
pub fn ago(now: u64, when: u64) -> String {
    let minutes = now.saturating_sub(when) / 60_000;
    let some = |n: u64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match minutes {
        0 => "just now".into(),
        1..60 => some(minutes, "minute"),
        60..1440 => some(minutes / 60, "hour"),
        1440..2880 => "yesterday".into(),
        2880..10080 => some(minutes / 1440, "day"),
        _ => snapshots::local_stamp(when)[..10].to_owned(),
    }
}

fn console_name(id: &str) -> String {
    packs::for_console(id)
        .map(|p| p.console_name.clone())
        .unwrap_or_else(|| id.to_uppercase())
}

fn look(list: &[RecentGame], cx: &mut App) {
    gone::look(cx, list.iter().flat_map(RecentGame::paths));
}

fn pick(placeholder: &'static str, command: &'static str, window: &mut Window, cx: &mut App) {
    let list = list();
    look(&list, cx);
    let now = snapshots::now_ms();
    let items = list
        .iter()
        .map(|g| {
            let missing = g.gone(cx).map(|_| "missing".to_owned());
            let parts = [
                Some(g.name()),
                Some(console_name(&g.console)),
                Some(g.serial.clone()),
                Some(missing.unwrap_or_else(|| ago(now, g.when))),
            ];
            QuickPickItem {
                label: parts
                    .into_iter()
                    .flatten()
                    .filter(|p| !p.is_empty())
                    .collect::<Vec<_>>()
                    .join("  ·  ")
                    .into(),
                keys: None,
                keywords: vec![g.file.clone().into(), g.configuration.clone().into()],
                run: RunCommand::with_arg(command, g.key()),
            }
        })
        .collect();
    quick_input::show(placeholder, items, window, cx);
}

/// A card's width and height, and the height its cover stands in.
const CARD: f32 = 108.;
pub const CARD_HEIGHT: f32 = 196.;
const COVER: f32 = 152.;

/// The newest games as cards for the Welcome page: the box, the title, and when. A click starts the game.
pub fn cards(most: usize, cx: &mut App) -> Vec<AnyElement> {
    let list = list();
    look(&list, cx);
    let now = snapshots::now_ms();
    list.into_iter()
        .take(most)
        .map(|g| card(g, now, cx))
        .collect()
}

fn card(g: RecentGame, now: u64, cx: &mut App) -> AnyElement {
    let name = g.name();
    let key = g.key();
    let missing = g.gone(cx);
    let cover = game_art::cover(cx, &g.art());
    let aspect = match &cover {
        Cover::Ready(_, aspect) => *aspect,
        _ => game_art::CASE_ASPECT,
    };
    let tip: SharedString = match &missing {
        Some(path) => format!("{} is not there any more", path.display()),
        None => format!("Start {name} ({})", g.configuration),
    }
    .into();
    let about = match (&missing, console_name(&g.console)) {
        (Some(_), _) => "Missing".to_owned(),
        (None, console) if console.is_empty() => ago(now, g.when),
        (None, _) => format!("{} · {}", g.console.to_uppercase(), ago(now, g.when)),
    };
    let group: SharedString = format!("recent-game-{key}").into();
    let (start_key, remove_key) = (key.clone(), key.clone());
    div()
        .id(group.clone())
        .group(group.clone())
        .relative()
        .flex_none()
        .w(px(CARD))
        .flex()
        .flex_col()
        .gap(px(6.))
        .cursor_pointer()
        .child(
            div()
                .h(px(COVER))
                .flex()
                .flex_col()
                .justify_end()
                .items_center()
                .when(missing.is_some(), |d| d.opacity(0.4))
                .child(run_info::cover_box_sized(
                    cover,
                    &name,
                    CARD.min(COVER * aspect),
                )),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .text_size(px(12.5))
                .child(
                    div()
                        .group_hover(group.clone(), |s| s.text_color(theme::text_link()))
                        .when(missing.is_some(), |d| {
                            d.text_color(theme::description_foreground())
                        })
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(name),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::description_foreground())
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(about),
                ),
        )
        .child(
            div()
                .id("remove")
                .absolute()
                .top(px(2.))
                .right(px(2.))
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .bg(theme::editor_widget_bg())
                .invisible()
                .group_hover(group, |s| s.visible())
                .child(icon(icons::CLOSE, px(14.)))
                .tooltip(|w, cx| Tooltip::new("Remove from Recent").build(w, cx))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    remove(&remove_key, cx)
                }),
        )
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .on_click(move |_, window, cx| {
            commands::execute_with(START, Some(start_key.clone().into()), window, cx)
        })
        .into_any_element()
}

/// The configuration that starts a game's file on `console`, with what the file answers: the one used last of those
/// that ask for one file only, else the first.
fn starter(console: &str, file: &str, cx: &App) -> Option<(LaunchConfig, Vec<(String, String)>)> {
    let fits = |c: &LaunchConfig| {
        let own = console_of(&c.name, cx);
        own.is_empty() || own == console
    };
    let all = launch::configurations(cx).into_iter().filter(fits);
    let mut all: Vec<_> = all
        .filter_map(|c| match &c.files()[..] {
            [one] => Some((c.clone(), vec![(one.clone(), file.to_owned())])),
            _ => None,
        })
        .collect();
    let used = list().into_iter().map(|g| g.configuration);
    let at = used.filter_map(|name| all.iter().position(|(c, _)| c.name == name));
    let at = at.into_iter().next().unwrap_or(0);
    (at < all.len()).then(|| all.swap_remove(at))
}

/// Starts a game another feature names: `{"console": "ps2", "file": "D:\\game.iso"}`.
fn start_file(game: &str, window: &mut Window, cx: &mut App) {
    let game: Value = serde_json::from_str(game).unwrap_or_default();
    let text = |key: &str| game[key].as_str().unwrap_or_default().to_owned();
    let (console, file) = (text("console"), text("file"));
    match starter(&console, &file, cx) {
        Some((c, answers)) => {
            super::show_run(cx);
            launch::start_with_files(c, answers, window, cx);
        }
        None => notifications::info(
            cx,
            format!(
                "No launch configuration starts {file}: Studio has no emulator set up for {} games.",
                console.to_uppercase()
            ),
        ),
    }
}

pub fn activate(cx: &mut App) {
    let by_file = Command::with_arg(START_FILE, "Start Game", |game, window, cx| {
        start_file(&game.unwrap_or_default(), window, cx)
    });
    commands::register(cx, by_file.category("Run").hidden());
    for command in [
        Command::with_arg(START, "Start Recent Game…", |arg, window, cx| match arg {
            Some(key) => start(key.to_string(), window, cx),
            None => pick("Start which game?", START, window, cx),
        }),
        Command::with_arg(REMOVE, "Remove Recent Game…", |arg, window, cx| match arg {
            Some(key) => remove(&key, cx),
            None => pick("Remove which game from the list?", REMOVE, window, cx),
        }),
        Command::new(CLEAR, "Clear Recent Games", |_, cx| save(&[], cx)),
    ] {
        commands::register(cx, command.category("Run").enabled(|_| any()));
    }
    menus::register(cx, MenuEntry::new("run", "1_debug", 1.5, START));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(file: &str, when: u64) -> RecentGame {
        RecentGame {
            console: "ps2".into(),
            configuration: "Ps2Emulator: BIOS and game disc".into(),
            file: file.into(),
            answers: vec![("Choose a game disc".into(), file.into())],
            when,
            ..Default::default()
        }
    }

    #[gpui_kit::test]
    fn a_file_is_started_by_what_asks_for_one(cx: &mut gpui_kit::TestAppContext) {
        use crate::platform::configuration::{self, Kind, Section, Setting};
        const KEY: &str = "console.launchConfigurations";
        cx.update(|cx| {
            let setting = Setting::new(KEY, Kind::Json, json!([]), "");
            let section = Section {
                id: "test",
                title: "Test",
                order: 0,
                settings: vec![setting],
                parent: None,
            };
            configuration::register(cx, section);
            configuration::set_unsaved(
                cx,
                KEY,
                json!([
                    { "name": "BIOS", "program": "a.exe", "args": [] },
                    { "name": "Two", "program": "a.exe", "args": ["${pickFile:A}", "${pickFile:B}"] },
                    { "name": "Disc", "program": "a.exe", "args": ["--disc", "${pickFile:A game}"] },
                ]),
            );
            let (c, answers) = starter("ps2", "D:\\a.iso", cx).unwrap();
            assert_eq!(c.name, "Disc");
            assert_eq!(answers, [("A game".to_owned(), "D:\\a.iso".to_owned())]);
            configuration::set_unsaved(cx, KEY, json!([]));
            assert!(starter("psp", "a.iso", cx).is_none());
        });
    }

    #[test]
    fn a_game_started_again_moves_up_and_keeps_what_was_known() {
        let mut list = Vec::new();
        put_first(
            &mut list,
            RecentGame {
                title: "SOCOM II".into(),
                serial: "SCUS-97275".into(),
                ..game("D:\\Games\\socom2.iso", 1)
            },
        );
        put_first(&mut list, game("D:\\Games\\other.iso", 2));
        put_first(
            &mut list,
            RecentGame {
                configuration: "Mine".into(),
                ..game("d:/games/SOCOM2.iso", 3)
            },
        );
        assert_eq!(list.len(), 2);
        assert_eq!(
            (
                list[0].title.as_str(),
                list[0].when,
                list[0].configuration.as_str()
            ),
            ("SOCOM II", 3, "Mine")
        );
        assert_eq!(list[1].name(), "other");
        for i in 0..MOST + 2 {
            put_first(&mut list, game(&format!("{i}.iso"), 4));
        }
        assert_eq!(list.len(), MOST);
        // The same disc in a workspace is another entry: it runs with that one's cards and firmware.
        let mut in_workspace = game("0.iso", 5);
        in_workspace.workspace = "C:\\w.cdps2".into();
        assert_ne!(in_workspace.key(), game("0.iso", 5).key());
    }

    #[test]
    fn entries_survive_the_state_file() {
        let g = RecentGame {
            title: "Game".into(),
            serial: "SLUS-20001".into(),
            ..game("D:\\a.iso", 7)
        };
        assert_eq!(parse(&to_json(&g)), Some(g));
        assert_eq!(parse(&json!({ "file": "x.iso" })), None);
    }

    #[test]
    fn says_how_long_ago() {
        const MINUTE: u64 = 60_000;
        let now = 1_800_000_000_000;
        let at = |minutes: u64| ago(now, now - minutes * MINUTE);
        assert_eq!(at(0), "just now");
        assert_eq!(at(1), "1 minute ago");
        assert_eq!(at(150), "2 hours ago");
        assert_eq!(at(1500), "yesterday");
        assert_eq!(at(4 * 1440), "4 days ago");
        assert_eq!(at(30 * 1440).len(), 10);
    }

    #[gpui_kit::test]
    fn a_launch_is_remembered_once_it_has_a_game(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            launched("BIOS only", &[], None, cx);
            assert!(list().is_empty());
            let picked = [("Choose a game disc".to_owned(), "D:\\a.iso".to_owned())];
            launched("With a disc", &picked, None, cx);
            assert_eq!(list().len(), 1);
            assert_eq!(list()[0].answers, picked);
            remove(&list()[0].key(), cx);
            assert!(list().is_empty());
        });
    }
}
