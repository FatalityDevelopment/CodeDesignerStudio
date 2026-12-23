//! Game Compatibility, per console (`web/src/contrib/console/compatibility.tsx`): every game the console's pack
//! lists (and any tested or added here), with its box cover, and how well our emulators run it, as we test it (our
//! own list, not PCSX2's). Each game has a status, notes, and when, with which emulator and which version it was
//! last tested. Each console's list is a JSON file in its pack (console.json "compatibility", compatibility.json when
//! it names none), so it ships with the pack and is shared through its repository. Games the pack does not list keep
//! their title (and region) in the file:
//!
//!   { "emulator": "Ps2Emulator", "games": { "SCUS-97275": { "status": "playable", "notes": "…",
//!     "tested": "2026-12-01", "emulator": "Ps2Emulator", "version": "0.1.0" },
//!     "AMCE": { "status": "ingame", "title": "Mario Kart DS", "region": "USA", … } } }

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, Render, Rgba, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba, uniform_list,
};
use serde_json::{Map, Value, json};

use super::{
    game_art::{self, Game, normalize_serial},
    run_info, target,
};
use crate::{
    base::icons::{self, icon},
    contrib::packs::{self, Pack},
    platform::{commands, contributions::EditorInput, notifications, output},
    theme,
    workbench::{
        self,
        page::{self, muted, tool},
        quick_input,
    },
};

pub const COMPATIBILITY: &str = "console.compatibility";

/// The statuses, worst first: id, name, what it means, colour.
pub const STATUSES: [(&str, &str, &str, u32); 6] = [
    (
        "nothing",
        "Nothing",
        "Does not boot, or crashes at once.",
        0xc74e39,
    ),
    (
        "intro",
        "Intro",
        "Shows logos or the intro, then stops.",
        0xd18616,
    ),
    (
        "menus",
        "Menus",
        "Reaches the menus, not the game.",
        0xb89500,
    ),
    (
        "ingame",
        "In-game",
        "Plays, with problems that spoil it.",
        0x3794ff,
    ),
    (
        "playable",
        "Playable",
        "Plays through, with minor problems.",
        0x2ea043,
    ),
    ("perfect", "Perfect", "No problems found.", 0x8957e5),
];

fn status_of(id: &str) -> Option<(&'static str, &'static str, &'static str, u32)> {
    STATUSES.iter().find(|s| s.0 == id).copied()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    pub status: String,
    pub notes: Option<String>,
    pub tested: Option<String>,
    pub version: Option<String>,
    /// The emulator it was tested with, when not the file's.
    pub emulator: Option<String>,
    /// For a game the pack's game list does not have: its name and region.
    pub title: Option<String>,
    pub region: Option<String>,
    /// What Studio does not know of it, kept as it is.
    pub extra: Map<String, Value>,
}

/// The fields of an entry Studio reads.
const FIELDS: [&str; 7] = [
    "status", "notes", "tested", "emulator", "version", "title", "region",
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompatFile {
    pub emulator: Option<String>,
    /// By normalized serial, sorted.
    pub games: BTreeMap<String, Entry>,
    /// Entries Studio does not show (a status it does not know), by serial, kept as they are.
    pub others: Map<String, Value>,
}

/// A compatibility file's text as entries (those with an unknown status, or broken, only kept).
pub fn parse_compat(text: &str) -> Result<CompatFile, String> {
    let data: Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    if !data.is_object() || !(data["games"].is_object() || data["games"].is_null()) {
        return Err("it is not a compatibility list".into());
    }
    let mut others = Map::new();
    let str_of = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let mut games = BTreeMap::new();
    for (serial, e) in data["games"].as_object().into_iter().flatten() {
        let Some(status) = e["status"].as_str().filter(|s| status_of(s).is_some()) else {
            others.insert(serial.clone(), e.clone());
            continue;
        };
        games.insert(
            normalize_serial(serial),
            Entry {
                status: status.to_owned(),
                notes: str_of(e, "notes"),
                tested: str_of(e, "tested"),
                version: str_of(e, "version"),
                emulator: str_of(e, "emulator"),
                title: str_of(e, "title"),
                region: str_of(e, "region"),
                extra: e
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(k, _)| !FIELDS.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect(),
            },
        );
    }
    Ok(CompatFile {
        emulator: data["emulator"].as_str().map(str::to_owned),
        games,
        others,
    })
}

/// The file as written: games by serial, sorted, two-space JSON.
pub fn serialize_compat(file: &CompatFile) -> String {
    let mut games = Map::new();
    for (serial, e) in &file.others {
        if !file.games.contains_key(&normalize_serial(serial)) {
            games.insert(serial.clone(), e.clone());
        }
    }
    for (serial, e) in &file.games {
        let mut o = Map::new();
        o.insert("status".into(), json!(e.status));
        for (k, v) in [
            ("notes", &e.notes),
            ("tested", &e.tested),
            ("emulator", &e.emulator),
            ("version", &e.version),
            ("title", &e.title),
            ("region", &e.region),
        ] {
            if let Some(v) = v {
                o.insert(k.into(), json!(v));
            }
        }
        o.extend(e.extra.clone());
        games.insert(serial.clone(), Value::Object(o));
    }
    let mut root = Map::new();
    if let Some(e) = &file.emulator {
        root.insert("emulator".into(), json!(e));
    }
    root.insert("games".into(), Value::Object(games));
    format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(root)).unwrap_or_default()
    )
}

/// A game as the page lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct ListedGame {
    pub serial: String,
    pub title: String,
    pub region: String,
}

/// The games a console's page lists after its pack's: those its compatibility file has that the pack does not (by the
/// title kept with them), then the game running now if neither has it.
pub fn other_games(
    listed: &HashSet<String>,
    file: &CompatFile,
    running: Option<&ListedGame>,
) -> Vec<ListedGame> {
    let mut out: Vec<ListedGame> = file
        .games
        .iter()
        .filter(|(serial, _)| !listed.contains(*serial))
        .map(|(serial, e)| ListedGame {
            serial: serial.clone(),
            title: e.title.clone().unwrap_or_else(|| serial.clone()),
            region: e.region.clone().unwrap_or_default(),
        })
        .collect();
    if let Some(r) = running {
        let key = normalize_serial(&r.serial);
        if !listed.contains(&key) && !file.games.contains_key(&key) {
            out.push(r.clone());
        }
    }
    out
}

/// A game with what the list is searched and sorted by, worked out once: a console's list has thousands.
#[derive(Debug)]
struct Row {
    game: ListedGame,
    key: String,
    title: String,
    serials: String,
}

impl Row {
    fn new(game: ListedGame) -> Rc<Self> {
        let key = normalize_serial(&game.serial);
        Rc::new(Self {
            title: game.title.to_lowercase(),
            serials: format!("{} {key}", game.serial).to_lowercase(),
            key,
            game,
        })
    }
}

fn by_title(a: &Rc<Row>, b: &Rc<Row>) -> std::cmp::Ordering {
    a.title.cmp(&b.title).then_with(|| a.key.cmp(&b.key))
}

/// A console's pack's games by title, kept while the page shows that console.
#[derive(Default)]
struct PackGames {
    console: String,
    rows: Vec<Rc<Row>>,
    keys: HashSet<String>,
}

/// The page's list, worked out again only when something it depends on changed.
struct Listing {
    revision: u64,
    running: Option<ListedGame>,
    query: String,
    region: String,
    filter: Filter,
    /// Every game of the console, by key.
    all: Rc<HashMap<String, Rc<Row>>>,
    regions: Rc<Vec<String>>,
    shown: Rc<Vec<Rc<Row>>>,
}

/// The games shown: filtered, the running game first, then tested games, then the rest, each by title. `rows` are by
/// title already.
fn shown_rows(
    rows: &[Rc<Row>],
    file: &CompatFile,
    query: &str,
    region: &str,
    filter: Filter,
    running: Option<&str>,
) -> Vec<Rc<Row>> {
    let mut groups: [Vec<Rc<Row>>; 3] = Default::default();
    for row in rows {
        if !region.is_empty() && row.game.region != region {
            continue;
        }
        if !query.is_empty() && !row.title.contains(query) && !row.serials.contains(query) {
            continue;
        }
        let entry = file.games.get(&row.key);
        let keep = match filter {
            Filter::All => true,
            Filter::Tested => entry.is_some(),
            Filter::Untested => entry.is_none(),
            Filter::Status(s) => entry.is_some_and(|e| e.status == s),
        };
        if keep {
            let rank = if Some(row.key.as_str()) == running {
                0
            } else if entry.is_some() {
                1
            } else {
                2
            };
            groups[rank].push(row.clone());
        }
    }
    groups.into_iter().flatten().collect()
}

/// Where a pack keeps its compatibility list.
fn compat_path(pack: &Pack) -> PathBuf {
    let name = pack.manifest["console"]["compatibility"]
        .as_str()
        .unwrap_or("compatibility.json");
    pack.dir.join(name)
}

fn today() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    date_of(now + output::local_offset_seconds())
}

/// The date of a time in seconds since 1970, as its clock reads.
fn date_of(seconds: i64) -> String {
    // Days since 1970 to a civil date (Howard Hinnant's algorithm).
    let days = seconds.div_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

pub fn show(window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(
        EditorInput {
            type_id: COMPATIBILITY,
            resource: "console-compatibility".into(),
            title: "Game Compatibility".into(),
            icon: icons::CHECKLIST,
            description: None,
        },
        true,
        window,
        cx,
    );
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Filter {
    All,
    Tested,
    Untested,
    Status(&'static str),
}

pub struct Compatibility {
    focus: FocusHandle,
    console: Option<String>,
    file: CompatFile,
    problem: Option<String>,
    query: Entity<InputState>,
    region: String,
    filter: Filter,
    selected: Option<String>,
    notes: Entity<TextareaState>,
    /// The game the notes field holds, and a count to save them a moment after typing stops.
    notes_for: Option<String>,
    notes_serial: u64,
    /// The notes field says something not in the file yet.
    notes_unsaved: bool,
    loading: bool,
    /// The file is there but did not load: nothing is written over it.
    unreadable: bool,
    pack_games: PackGames,
    /// Counts the changes to `file`.
    revision: u64,
    listing: Option<Listing>,
    _subscriptions: Vec<Subscription>,
}

impl Compatibility {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search titles and serials"));
        let notes = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(4, 10)
                .placeholder("What works, what does not, settings it needs…")
        });
        let subs = vec![
            cx.subscribe(&query, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&notes, |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) && !this.loading {
                    this.notes_changed(cx);
                }
            }),
            // Notes typed just before the page or Studio is closed.
            cx.on_release(|this, cx| this.flush_notes(cx)),
            cx.on_app_quit(|this, cx| {
                this.flush_notes(cx);
                async {}
            }),
        ];
        let mut this = Self {
            focus: cx.focus_handle(),
            console: None,
            file: CompatFile::default(),
            problem: None,
            query,
            region: String::new(),
            filter: Filter::All,
            selected: None,
            notes,
            notes_for: None,
            notes_serial: 0,
            notes_unsaved: false,
            loading: false,
            unreadable: false,
            pack_games: PackGames::default(),
            revision: 0,
            listing: None,
            _subscriptions: subs,
        };
        let first = this.default_console(cx);
        this.choose_console(first, cx);
        this
    }

    fn consoles(cx: &App) -> Vec<Arc<Pack>> {
        packs::active(cx)
            .into_iter()
            .filter(|p| !p.console_id.is_empty())
            .collect()
    }

    /// The running console, else the first whose pack lists games, else the first.
    fn default_console(&self, cx: &App) -> Option<String> {
        let all = Self::consoles(cx);
        let running = target::is_connected(cx)
            .then(|| {
                target::description(cx)
                    .and_then(|d| d.system.as_ref())
                    .map(|s| s.id.clone())
            })
            .flatten();
        running
            .filter(|r| all.iter().any(|p| &p.console_id == r))
            .or_else(|| {
                all.iter()
                    .find(|p| p.manifest["console"]["gameList"].is_string())
                    .or(all.first())
                    .map(|p| p.console_id.clone())
            })
    }

    fn pack(&self, cx: &App) -> Option<Arc<Pack>> {
        let id = self.console.as_ref()?;
        Self::consoles(cx).into_iter().find(|p| &p.console_id == id)
    }

    fn choose_console(&mut self, console: Option<String>, cx: &mut Context<Self>) {
        self.flush_notes(cx);
        self.notes_for = None;
        self.console = console;
        self.selected = None;
        self.region.clear();
        self.filter = Filter::All;
        self.read_file(cx);
        cx.notify();
    }

    /// Reads the console's list. One that is there but does not load is not taken for an empty one.
    fn read_file(&mut self, cx: &App) {
        let read = match self.pack(cx) {
            Some(p) => match std::fs::read_to_string(compat_path(&p)) {
                Ok(text) => parse_compat(&text),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(CompatFile::default()),
                Err(e) => Err(e.to_string()),
            },
            None => Ok(CompatFile::default()),
        };
        self.revision += 1;
        self.unreadable = read.is_err();
        self.problem = read.as_ref().err().map(|e| {
            format!(
                "The compatibility list did not load ({e}). It is left as it is, and nothing can be changed here until it is repaired."
            )
        });
        self.file = read.unwrap_or_default();
    }

    /// Whether the list can be changed: one that did not load is read again first, in case it was repaired.
    fn can_change(&mut self, cx: &mut Context<Self>) -> bool {
        if self.unreadable {
            self.read_file(cx);
        }
        if self.unreadable {
            let problem = self.problem.clone().unwrap_or_default();
            output::log(cx, format!("[error] {problem}"));
        }
        cx.notify();
        !self.unreadable
    }

    fn save(&mut self, cx: &mut App) {
        self.revision += 1;
        let Some(pack) = self.pack(cx) else {
            output::log(
                cx,
                "[error] This console's pack keeps no compatibility list.",
            );
            return;
        };
        if self.unreadable {
            return;
        }
        if let Err(e) = crate::base::safe_file::write_quick(
            &compat_path(&pack),
            serialize_compat(&self.file).as_bytes(),
        ) {
            output::log(cx, format!("[error] Saving the compatibility list: {e}"));
        }
    }

    /// Puts what was typed as notes in the file now: before the field shows another game, or goes.
    fn flush_notes(&mut self, cx: &mut App) {
        if !std::mem::take(&mut self.notes_unsaved) {
            return;
        }
        let Some(key) = self.notes_for.clone() else {
            return;
        };
        let text = self.notes.read(cx).value().trim().to_owned();
        let notes = (!text.is_empty()).then_some(text);
        if let Some(entry) = self.file.games.get_mut(&key)
            && entry.notes != notes
        {
            entry.notes = notes;
            self.save(cx);
        }
    }

    fn running_game(&self, cx: &App) -> Option<ListedGame> {
        if !target::is_connected(cx) {
            return None;
        }
        let d = target::description(cx)?;
        if d.system.as_ref().map(|s| &s.id) != self.console.as_ref() {
            return None;
        }
        let g = d.game.as_ref()?;
        let serial = if g.serial.is_empty() {
            g.title.clone()
        } else {
            g.serial.clone()
        };
        (!serial.is_empty()).then(|| ListedGame {
            title: if g.title.is_empty() {
                serial.clone()
            } else {
                g.title.clone()
            },
            serial,
            region: g.region.clone(),
        })
    }

    /// Brings the pack's games and the list shown up to date.
    fn update_listing(&mut self, running: Option<ListedGame>, cx: &App) {
        let console = self.console.clone().unwrap_or_default();
        if self.pack_games.console != console {
            let mut rows: Vec<Rc<Row>> = game_art::game_list(&console)
                .into_iter()
                .map(|(serial, g)| {
                    Row::new(ListedGame {
                        serial,
                        title: g.title,
                        region: g.region,
                    })
                })
                .collect();
            rows.sort_by(by_title);
            self.pack_games = PackGames {
                keys: rows.iter().map(|r| r.key.clone()).collect(),
                console,
                rows,
            };
            self.listing = None;
        }
        let query = self.query.read(cx).value().trim().to_lowercase();
        let same_games = self
            .listing
            .as_ref()
            .filter(|l| l.revision == self.revision && l.running == running);
        if same_games
            .is_some_and(|l| l.query == query && l.region == self.region && l.filter == self.filter)
        {
            return;
        }
        let kept = same_games.map(|l| (l.all.clone(), l.regions.clone()));
        let mut rows = self.pack_games.rows.clone();
        let others = other_games(&self.pack_games.keys, &self.file, running.as_ref());
        if !others.is_empty() {
            rows.extend(others.into_iter().map(Row::new));
            rows.sort_by(by_title);
        }
        let (all, regions) = kept.unwrap_or_else(|| {
            let regions: HashSet<&str> = rows
                .iter()
                .map(|r| r.game.region.as_str())
                .filter(|r| !r.is_empty())
                .collect();
            let mut regions: Vec<String> = regions.into_iter().map(str::to_owned).collect();
            regions.sort();
            let all = rows.iter().map(|r| (r.key.clone(), r.clone())).collect();
            (Rc::new(all), Rc::new(regions))
        });
        let running_key = running.as_ref().map(|r| normalize_serial(&r.serial));
        let shown = Rc::new(shown_rows(
            &rows,
            &self.file,
            &query,
            &self.region,
            self.filter,
            running_key.as_deref(),
        ));
        self.listing = Some(Listing {
            revision: self.revision,
            running,
            query,
            region: self.region.clone(),
            filter: self.filter,
            all,
            regions,
            shown,
        });
    }

    /// Today, and the emulator running this console now (its name too, when the file is another's).
    fn tested_now(&self, cx: &App) -> (String, Option<String>, Option<String>) {
        let hello = target::console(cx)
            .filter(|_| self.running_game(cx).is_some() || target::is_connected(cx))
            .filter(|_| {
                target::description(cx)
                    .and_then(|d| d.system.as_ref())
                    .map(|s| &s.id)
                    == self.console.as_ref()
            })
            .and_then(|c| c.hello.clone());
        let version = hello
            .as_ref()
            .map(|h| h.emulator_version.clone())
            .filter(|v| !v.is_empty());
        let emulator = hello
            .map(|h| h.emulator_name)
            .filter(|n| !n.is_empty() && Some(n) != self.file.emulator.as_ref());
        (today(), version, emulator)
    }

    /// Sets (or with None clears) a game's entry, keeping the name of a game the pack does not list.
    fn set_entry(
        &mut self,
        serial: &str,
        change: Option<impl FnOnce(&mut Entry)>,
        game: Option<&ListedGame>,
        cx: &mut Context<Self>,
    ) {
        if !self.can_change(cx) {
            return;
        }
        let running_emulator = target::console(cx)
            .and_then(|c| c.hello.as_ref())
            .map(|h| h.emulator_name.clone())
            .filter(|_| self.running_game(cx).is_some());
        match change {
            None => {
                self.file.games.remove(serial);
                self.notes_unsaved = false;
                self.notes_for = None;
            }
            Some(change) => {
                let entry = self
                    .file
                    .games
                    .entry(serial.to_owned())
                    .or_insert_with(|| Entry {
                        status: "nothing".into(),
                        ..Default::default()
                    });
                if !self.pack_games.keys.contains(serial)
                    && let Some(g) = game
                {
                    entry.title = Some(g.title.clone());
                    entry.region = Some(g.region.clone()).filter(|r| !r.is_empty());
                }
                change(entry);
                if entry.notes.as_deref().is_some_and(str::is_empty) {
                    entry.notes = None;
                }
            }
        }
        if self.file.emulator.is_none() {
            self.file.emulator = running_emulator;
        }
        // An entry names its emulator only when it is not the file's.
        if let Some(e) = self.file.games.get_mut(serial)
            && e.emulator.is_some()
            && e.emulator == self.file.emulator
        {
            e.emulator = None;
        }
        self.save(cx);
        cx.notify();
    }

    fn mark(
        &mut self,
        serial: String,
        status: &'static str,
        game: ListedGame,
        cx: &mut Context<Self>,
    ) {
        let (tested, version, emulator) = self.tested_now(cx);
        self.set_entry(
            &serial,
            Some(move |e: &mut Entry| {
                e.status = status.to_owned();
                e.tested = Some(tested);
                if version.is_some() {
                    e.version = version;
                }
                if emulator.is_some() {
                    e.emulator = emulator;
                }
            }),
            Some(&game),
            cx,
        );
    }

    fn notes_changed(&mut self, cx: &mut Context<Self>) {
        self.notes_serial += 1;
        self.notes_unsaved = true;
        let serial = self.notes_serial;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(700))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.notes_serial == serial {
                    this.flush_notes(cx);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn add_game(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self
            .pack(cx)
            .map(|p| p.console_name.clone())
            .unwrap_or_else(|| "console".into());
        let weak = cx.entity().downgrade();
        quick_input::prompt(
            format!(
                "Add a {name} game: its title, then \" | \" and its serial or game code (optional)"
            ),
            move |text, _, cx| {
                let (title, code) = match text.split_once('|') {
                    Some((t, c)) => (t.trim().to_owned(), c.trim().to_owned()),
                    None => (text.trim().to_owned(), String::new()),
                };
                if title.is_empty() {
                    return;
                }
                let key = normalize_serial(if code.is_empty() { &title } else { &code });
                let _ = weak.update(cx, |this, cx| {
                    if this.file.games.contains_key(&key) || this.pack_games.keys.contains(&key) {
                        this.selected = Some(key);
                        notifications::info(cx, format!("{title} is already listed."));
                        cx.notify();
                        return;
                    }
                    let game = ListedGame {
                        serial: key.clone(),
                        title,
                        region: String::new(),
                    };
                    this.mark(key.clone(), "nothing", game, cx);
                    this.selected = Some(key);
                });
            },
            window,
            cx,
        );
    }

    fn on_key(
        &mut self,
        e: &KeyDownEvent,
        shown: &[Rc<Row>],
        current: &str,
        cx: &mut Context<Self>,
    ) {
        let delta: isize = match e.keystroke.key.as_str() {
            "down" => 1,
            "up" => -1,
            _ => return,
        };
        let i = shown.iter().position(|r| r.key == current).unwrap_or(0) as isize;
        let next = (i + delta).clamp(0, shown.len() as isize - 1) as usize;
        if let Some(g) = shown.get(next) {
            self.selected = Some(g.key.clone());
            cx.notify();
        }
    }
}

fn dot(colour: u32) -> impl IntoElement {
    div()
        .size(px(8.))
        .flex_none()
        .rounded_full()
        .bg(rgb(colour))
}

fn pill(status: Option<&str>) -> AnyElement {
    match status.and_then(status_of) {
        Some((_, name, _, colour)) => div()
            .flex_none()
            .px(px(8.))
            .py(px(1.))
            .rounded(px(9.))
            .text_size(px(11.))
            .text_color(rgb(0xffffff))
            .bg(rgb(colour))
            .child(name)
            .into_any_element(),
        None => div()
            .flex_none()
            .px(px(8.))
            .py(px(1.))
            .rounded(px(9.))
            .text_size(px(11.))
            .border_1()
            .border_color(rgba(0xffffff26))
            .text_color(theme::description_foreground())
            .child("Untested")
            .into_any_element(),
    }
}

fn stat(id: SharedString, active: bool) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(4.))
        .rounded(px(3.))
        .cursor_pointer()
        .border_1()
        .border_color(if active {
            theme::focus_border()
        } else {
            rgba(0xffffff1a)
        })
        .when(active, |d| d.bg(rgba(0x0078d41f)))
        .hover(|s| s.bg(theme::toolbar_hover()))
}

fn badge(text: String, live: bool) -> impl IntoElement {
    let bg: Rgba = if live { rgb(0x2ea043) } else { rgb(0x0e639c) };
    div()
        .px(px(6.))
        .rounded(px(3.))
        .bg(bg)
        .text_color(rgb(0xffffff))
        .text_size(px(11.))
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .line_height(px(16.))
        .child(text)
}

impl Focusable for Compatibility {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Compatibility {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = Self::consoles(cx);
        if all.is_empty() {
            return div()
                .p(px(20.))
                .text_color(theme::description_foreground())
                .child("No console pack is installed. Install or enable one in the Consoles view.")
                .into_any_element();
        }
        let pack = self.pack(cx);
        let console = self.console.clone().unwrap_or_default();
        let running = self.running_game(cx);
        let running_key = running.as_ref().map(|r| normalize_serial(&r.serial));
        self.update_listing(running, cx);
        let Some((games, regions, shown)) = self
            .listing
            .as_ref()
            .map(|l| (l.all.clone(), l.regions.clone(), l.shown.clone()))
        else {
            return div().into_any_element();
        };
        let current = self
            .selected
            .as_ref()
            .and_then(|s| games.get(s))
            .or(shown.first())
            .cloned();
        let current_key = current.as_ref().map(|r| r.key.clone()).unwrap_or_default();
        // The notes field follows the game shown.
        if self.notes_for.as_deref() != Some(current_key.as_str()) {
            self.flush_notes(cx);
            self.notes_for = Some(current_key.clone());
            let text = self
                .file
                .games
                .get(&current_key)
                .and_then(|e| e.notes.clone())
                .unwrap_or_default();
            self.loading = true;
            self.notes.update(cx, |s, cx| s.set_value(text, window, cx));
            self.loading = false;
        }
        let total = games.len();
        let tested = self.file.games.len();
        let mut counts = std::collections::HashMap::new();
        for e in self.file.games.values() {
            *counts.entry(e.status.clone()).or_insert(0usize) += 1;
        }

        // The header: the title, the console, Add Game…, how many are tested.
        let weak = cx.entity().downgrade();
        let consoles_menu = all.clone();
        let tested_line = format!(
            "{tested} of {total} games tested{}",
            self.file
                .emulator
                .as_ref()
                .map(|e| format!(" with {e}"))
                .unwrap_or_default()
        );
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(page::header("Game Compatibility", tested_line).flex_1());
        if all.len() > 1 {
            let current_console = console.clone();
            header = header.child(
                page::picker(
                    "compat-console",
                    pack.as_ref()
                        .map(|p| p.console_name.clone())
                        .unwrap_or_default(),
                )
                .dropdown_menu(move |mut menu, _, _| {
                    for p in &consoles_menu {
                        let (id, weak) = (p.console_id.clone(), weak.clone());
                        menu = menu.item(
                            PopupMenuItem::new(p.console_name.clone())
                                .checked(p.console_id == current_console)
                                .on_click(move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.choose_console(Some(id.clone()), cx)
                                    });
                                }),
                        );
                    }
                    menu
                }),
            );
        }
        header = header.child(
            tool(
                "compat-add",
                icons::ADD,
                Some("Add Game…".into()),
                true,
                false,
            )
            .tooltip(|w, cx| {
                Tooltip::new("Add a game this console's pack does not list").build(w, cx)
            })
            .on_click(cx.listener(|this, _, window, cx| this.add_game(window, cx))),
        );

        // The counts, each a filter.
        let mut stats = div().flex().flex_wrap().gap(px(6.));
        let set_filter = |f: Filter| {
            cx.listener(move |this: &mut Self, _: &gpui_kit::ClickEvent, _, cx| {
                this.filter = if this.filter == f { Filter::All } else { f };
                cx.notify();
            })
        };
        stats = stats
            .child(
                stat("compat-all".into(), self.filter == Filter::All)
                    .child("All")
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child(total.to_string()),
                    )
                    .on_click(set_filter(Filter::All)),
            )
            .child(
                stat("compat-tested".into(), self.filter == Filter::Tested)
                    .child("Tested")
                    .child(
                        div()
                            .font_weight(gpui_kit::FontWeight::BOLD)
                            .child(tested.to_string()),
                    )
                    .on_click(set_filter(Filter::Tested)),
            );
        for (id, name, hint, colour) in STATUSES {
            stats = stats.child(
                stat(
                    format!("compat-{id}").into(),
                    self.filter == Filter::Status(id),
                )
                .child(dot(colour))
                .child(name)
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .child(counts.get(id).copied().unwrap_or(0).to_string()),
                )
                .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                .on_click(set_filter(Filter::Status(id))),
            );
        }
        stats = stats.child(
            stat("compat-untested".into(), self.filter == Filter::Untested)
                .child("Untested")
                .child(
                    div()
                        .font_weight(gpui_kit::FontWeight::BOLD)
                        .child((total - tested.min(total)).to_string()),
                )
                .on_click(set_filter(Filter::Untested)),
        );

        // The list.
        let weak = cx.entity().downgrade();
        let region_label = if self.region.is_empty() {
            "All regions".to_owned()
        } else {
            self.region.clone()
        };
        let region_now = self.region.clone();
        let regions_menu = regions.clone();
        let filters = div()
            .flex()
            .gap(px(6.))
            .child(div().flex_1().child(Input::new(&self.query).small()))
            .child(page::picker("compat-region", region_label).dropdown_menu(
                move |mut menu, _, _| {
                    for r in std::iter::once(String::new()).chain(regions_menu.iter().cloned()) {
                        let weak = weak.clone();
                        let label = if r.is_empty() {
                            "All regions".to_owned()
                        } else {
                            r.clone()
                        };
                        menu =
                            menu.item(PopupMenuItem::new(label).checked(r == region_now).on_click(
                                move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.region = r.clone();
                                        cx.notify();
                                    });
                                },
                            ));
                    }
                    menu
                },
            ));
        let rows = shown.clone();
        let file = self.file.clone();
        let selected_key = current_key.clone();
        let running_row = running_key.clone();
        let weak = cx.entity().downgrade();
        let system = console.clone();
        let list = uniform_list("compat-rows", rows.len(), move |range, _, cx| {
            range
                .map(|i| {
                    let (g, key) = (&rows[i].game, rows[i].key.clone());
                    let entry = file.games.get(&key);
                    let cover = game_art::cover(
                        cx,
                        &Game {
                            system: system.clone(),
                            serial: g.serial.clone(),
                            title: g.title.clone(),
                            file: String::new(),
                        },
                    );
                    let is_sel = key == selected_key;
                    let weak = weak.clone();
                    let k2 = key.clone();
                    let sub = format!(
                        "{}{}{}",
                        g.serial,
                        if g.region.is_empty() {
                            String::new()
                        } else {
                            format!(" · {}", g.region)
                        },
                        if Some(&key) == running_row.as_ref() {
                            " · running now"
                        } else {
                            ""
                        }
                    );
                    div()
                        .id(("compat-row", i))
                        .w_full()
                        .h(px(52.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(8.))
                        .cursor_pointer()
                        .when(is_sel, |d| d.bg(rgb(0x04395e)))
                        .when(!is_sel, |d| d.hover(|s| s.bg(theme::list_hover())))
                        .child(
                            div()
                                .w(px(32.))
                                .flex_none()
                                .child(run_info::cover_box_sized(cover, &g.title, 32.)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(g.title.clone()))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(theme::description_foreground())
                                        .child(sub),
                                ),
                        )
                        .child(pill(entry.map(|e| e.status.as_str())))
                        .on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                this.selected = Some(k2.clone());
                                cx.notify();
                            });
                        })
                })
                .collect()
        })
        .flex_1();
        let empty_note = if shown.is_empty() {
            Some(if games.is_empty() {
                format!(
                    "No {} games yet: its pack lists none. Start one, or Add Game…",
                    pack.as_ref()
                        .map(|p| p.console_name.clone())
                        .unwrap_or_default()
                )
            } else {
                "No games match.".to_owned()
            })
        } else {
            None
        };
        let list_pane = div()
            .flex()
            .flex_col()
            .w(px(420.))
            .flex_none()
            .gap(px(6.))
            .child(filters)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .rounded(px(3.))
                    .child(list),
            )
            .when_some(empty_note, |d, n| d.child(muted(n)));

        // The game shown.
        let detail: AnyElement =
            match current.clone() {
                None => div().into_any_element(),
                Some(row) => {
                    let g = &row.game;
                    let entry = self.file.games.get(&current_key).cloned();
                    let cover = game_art::cover(
                        cx,
                        &Game {
                            system: console.clone(),
                            serial: g.serial.clone(),
                            title: g.title.clone(),
                            file: String::new(),
                        },
                    );
                    let mut choices = div().flex().flex_wrap().gap(px(6.));
                    for (id, name, hint, colour) in STATUSES {
                        let on = entry.as_ref().is_some_and(|e| e.status == id);
                        let (key, game) = (current_key.clone(), g.clone());
                        choices = choices.child(
                            stat(format!("compat-set-{id}").into(), on)
                                .child(dot(colour))
                                .child(name)
                                .tooltip(move |w, cx| Tooltip::new(hint).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.mark(key.clone(), id, game.clone(), cx)
                                })),
                        );
                    }
                    let hint = entry
                        .as_ref()
                        .and_then(|e| status_of(&e.status))
                        .map(|s| s.2)
                        .unwrap_or("Not tested yet. Pick how far it gets.");
                    let tested_line = entry.as_ref().map(|e| {
                        let mut t = match &e.tested {
                            Some(d) => format!("Tested {d}"),
                            None => "Tested".into(),
                        };
                        if e.emulator.is_some() || e.version.is_some() {
                            let who = e
                                .emulator
                                .clone()
                                .or(self.file.emulator.clone())
                                .unwrap_or_else(|| "the emulator".into());
                            t.push_str(&format!(" with {who}"));
                            if let Some(v) = &e.version {
                                t.push_str(&format!(" {v}"));
                            }
                        }
                        t
                    });
                    let has_entry = entry.is_some();
                    let (k_again, k_clear, serial_archive, title_again) = (
                        current_key.clone(),
                        current_key.clone(),
                        g.serial.clone(),
                        g.title.clone(),
                    );
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .gap(px(16.))
                        .child(
                            div()
                                .flex_none()
                                .child(run_info::cover_box_sized(cover, &g.title, 180.)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .text_size(px(16.))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(g.title.clone()),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(4.))
                                        .child(badge(g.serial.clone(), false))
                                        .when(!g.region.is_empty(), |d| {
                                            d.child(badge(g.region.clone(), false))
                                        })
                                        .when(Some(&current_key) == running_key.as_ref(), |d| {
                                            d.child(badge("Running now".into(), true))
                                        }),
                                )
                                .child(
                                    div()
                                        .pt(px(6.))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child("Status"),
                                )
                                .child(choices)
                                .child(muted(hint))
                                .child(
                                    div()
                                        .pt(px(6.))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child("Notes"),
                                )
                                .child(
                                    div()
                                        .rounded(px(2.))
                                        .border_1()
                                        .border_color(theme::input_border())
                                        .bg(theme::input_bg())
                                        .when(!has_entry, |d| d.opacity(0.5))
                                        .child(
                                            Textarea::new(&self.notes)
                                                .appearance(false)
                                                .disabled(!has_entry),
                                        ),
                                )
                                .when_some(tested_line, |d, t| d.child(muted(t)))
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .gap(px(6.))
                                        .when(has_entry, |d| {
                                            d.child(
                                                tool(
                                                    "compat-again",
                                                    icons::HISTORY,
                                                    Some("Tested Again".into()),
                                                    true,
                                                    false,
                                                )
                                                .tooltip(|w, cx| {
                                                    Tooltip::new(
                                                    "Today, with the running emulator's version",
                                                )
                                                .build(w, cx)
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let (tested, version, emulator) =
                                                        this.tested_now(cx);
                                                    this.set_entry(
                                                        &k_again,
                                                        Some(move |e: &mut Entry| {
                                                            e.tested = Some(tested);
                                                            if version.is_some() {
                                                                e.version = version;
                                                            }
                                                            if emulator.is_some() {
                                                                e.emulator = emulator;
                                                            }
                                                        }),
                                                        None,
                                                        cx,
                                                    );
                                                    output::log(
                                                        cx,
                                                        format!(
                                                            "Marked {title_again} as tested today."
                                                        ),
                                                    );
                                                })),
                                            )
                                        })
                                        .child(
                                            tool(
                                                "compat-archive",
                                                icons::LIBRARY,
                                                Some("Cheats in the Archive".into()),
                                                true,
                                                false,
                                            )
                                            .on_click(
                                                move |_, window, cx| {
                                                    commands::execute_with(
                                                        "console.cheatArchive",
                                                        Some(serial_archive.clone().into()),
                                                        window,
                                                        cx,
                                                    )
                                                },
                                            ),
                                        )
                                        .when(has_entry, |d| {
                                            d.child(
                                                tool(
                                                    "compat-clear",
                                                    icons::DISCARD,
                                                    Some("Clear".into()),
                                                    true,
                                                    false,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.set_entry(
                                                        &k_clear,
                                                        None::<fn(&mut Entry)>,
                                                        None,
                                                        cx,
                                                    )
                                                })),
                                            )
                                        }),
                                ),
                        )
                        .into_any_element()
                }
            };

        let shown_keys = shown.clone();
        let key_now = current_key.clone();
        div()
            .id("compatibility")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, _, cx| {
                this.on_key(e, &shown_keys, &key_now, cx)
            }))
            .size_full()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(18.))
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground())
            .child(header)
            .child(stats)
            .when_some(self.problem.clone(), |d, p| {
                d.child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .text_color(rgb(0xcca700))
                        .child(icon(icons::WARNING, px(14.)))
                        .child(p),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(18.))
                    .child(list_pane)
                    .child(detail),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_known_statuses_by_normalized_serial_sorted() {
        let file = parse_compat(
            &json!({
                "emulator": "Ps2Emulator",
                "games": { "SLUS_216.93": { "status": "playable", "notes": "Fine", "tested": "2026-12-01", "version": "0.1.0" },
                           "SCUS-97275": { "status": "menus" }, "SLES-50000": { "status": "great" }, "SLES-50001": null }
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            file.games.keys().collect::<Vec<_>>(),
            ["SCUS-97275", "SLUS-21693"]
        );
        assert_eq!(file.games["SLUS-21693"].notes.as_deref(), Some("Fine"));
        let text = serialize_compat(&file);
        assert!(text.find("SCUS-97275") < text.find("SLUS-21693"));
        assert_eq!(parse_compat(&text).unwrap(), file);
    }

    #[test]
    fn keeps_the_name_and_emulator_of_games_the_pack_does_not_list() {
        let file = parse_compat(
            r#"{"games":{"AMCE":{"status":"ingame","title":"Mario Kart DS","region":"USA","emulator":"NdsEmulator","version":"0.2.0","notes":""}}}"#,
        )
        .unwrap();
        let e = &file.games["AMCE"];
        assert_eq!(
            (e.title.as_deref(), e.notes.as_deref()),
            (Some("Mario Kart DS"), None)
        );
        assert_eq!(parse_compat(&serialize_compat(&file)).unwrap(), file);
    }

    #[test]
    fn lists_the_pack_then_the_file_then_the_running_game() {
        let g = |s: &str, t: &str| ListedGame {
            serial: s.into(),
            title: t.into(),
            region: String::new(),
        };
        let listed = [g("SLUS-21693", "Listed")];
        let file = parse_compat(
            r#"{"games":{"SLUS-21693":{"status":"perfect"},"AMCE":{"status":"menus","title":"Mario Kart DS"},"ZZZZ":{"status":"nothing"}}}"#,
        )
        .unwrap();
        let keys = HashSet::from(["SLUS-21693".to_owned()]);
        let others = other_games(&keys, &file, Some(&g("ASME", "Super Mario 64 DS")));
        let titles: Vec<&str> = others.iter().map(|g| g.title.as_str()).collect();
        assert_eq!(titles, ["Mario Kart DS", "ZZZZ", "Super Mario 64 DS"]);
        assert_eq!(
            other_games(&keys, &file, Some(&g("slus_216.93", "Listed"))).len(),
            2
        );
        assert!(other_games(&HashSet::new(), &CompatFile::default(), None).is_empty());

        let mut rows: Vec<_> = listed.into_iter().chain(others).map(Row::new).collect();
        rows.sort_by(by_title);
        let shown = |query: &str, filter, running: Option<&str>| -> Vec<String> {
            shown_rows(&rows, &file, query, "", filter, running)
                .iter()
                .map(|r| r.key.clone())
                .collect()
        };
        assert_eq!(
            shown("", Filter::All, Some("ASME")),
            ["ASME", "SLUS-21693", "AMCE", "ZZZZ"]
        );
        assert_eq!(shown("mario", Filter::Tested, None), ["AMCE"]);
        assert_eq!(shown("slus", Filter::All, None), ["SLUS-21693"]);
        assert_eq!(shown("", Filter::Status("nothing"), None), ["ZZZZ"]);
    }

    #[test]
    fn keeps_what_it_does_not_know_and_refuses_a_damaged_list() {
        let text =
            r#"{"games":{"AMCE":{"status":"menus","link":"x"},"SLES-50000":{"status":"great"}}}"#;
        let again = serialize_compat(&parse_compat(text).unwrap());
        let (was, now): (Value, Value) = (
            serde_json::from_str(text).unwrap(),
            serde_json::from_str(&again).unwrap(),
        );
        assert_eq!(was, now);
        for damaged in ["", "{\"games\": {", "[]", "{\"games\": []}"] {
            assert!(parse_compat(damaged).is_err(), "{damaged}");
        }
    }

    #[test]
    fn writes_today_as_a_date() {
        let t = today();
        assert_eq!(t.len(), 10);
        assert_eq!(&t[4..5], "-");
        assert_eq!(date_of(1_798_588_799), "2026-12-29");
        assert_eq!(date_of(1_798_588_800), "2026-12-30");
    }
}
