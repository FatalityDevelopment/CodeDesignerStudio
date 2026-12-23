//! Code Coverage: which code ran (Trace.Coverage, capability `trace.execution`). Record, play, and every function
//! that ran is listed, by Studio's labels, or as a range of addresses where there is no name. Mark a moment, press
//! jump, and New Since Mark is the code that had not run before: "what runs when I press jump".
//!
//! The emulator counts each instruction, which can be hundreds of thousands of addresses: they are read about once a
//! second while the page is seen, and grouped, sorted and filtered away from the UI.

use std::{collections::HashMap, sync::Arc, time::Duration};

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{
    App, AppContext, AsyncApp, ClickEvent, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    Global, InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, relative, rgb, uniform_list,
};

use super::{
    cdp::{self, pb},
    labels::{self, Kind},
    map_views::thousands,
    no_emulator, target,
};
use crate::{
    base::icons,
    theme,
    workbench::page::{self, tool},
};

pub const COVERAGE: &str = "console.codeCoverage";
/// The emulators that record executions count them too.
pub const CAPABILITY: &str = "trace.execution";

/// How often the counts are read while recording: at least this far apart, and four times as long as a reading takes.
const POLL: Duration = Duration::from_secs(1);
const LONGEST_POLL: Duration = Duration::from_secs(10);
/// How often it is looked whether the page is seen again.
const LOOK: Duration = Duration::from_millis(250);
/// Code this close to the last instruction that ran belongs to the same range (what was jumped over between them).
const JOIN: u64 = 0x40;
/// The same for a named function whose size nothing says: its name covers more of what was jumped over.
const JOIN_NAMED: u64 = 0x200;
const ROW: f32 = 22.;

// ── From counts to rows ──────────────────────────────────────────────────────

/// An instruction that ran: its CPU (in `Hits::cpus`), address and count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Hit {
    cpu: u16,
    address: u64,
    count: u64,
}

/// What the emulator counted, by CPU and address.
#[derive(Clone, Debug, Default, PartialEq)]
struct Hits {
    cpus: Vec<String>,
    list: Vec<Hit>,
}

impl Hits {
    fn new(entries: Vec<pb::CoverageEntry>, mut cpus: Vec<String>) -> Self {
        let mut list: Vec<Hit> = Vec::with_capacity(entries.len());
        for e in entries.into_iter().filter(|e| e.count > 0) {
            let cpu = cpus.iter().position(|c| *c == e.cpu).unwrap_or_else(|| {
                cpus.push(e.cpu);
                cpus.len() - 1
            });
            list.push(Hit {
                cpu: cpu as u16,
                address: e.address,
                count: e.count,
            });
        }
        list.sort_unstable();
        Self { cpus, list }
    }
}

/// A CPU's names for code, by address, as grouping needs them.
#[derive(Clone, Debug, Default)]
struct Names {
    list: Vec<Name>,
    /// Labels are kept at addresses within this (`labels::label_address`).
    wraps: Option<u64>,
}

#[derive(Clone, Debug)]
struct Name {
    address: u64,
    name: SharedString,
    size: Option<u64>,
    function: bool,
}

impl Names {
    /// `list` in the order of its addresses.
    fn new(mut list: Vec<Name>, wraps: Option<u64>) -> Self {
        // A place named inside a function ends with it.
        let mut end = 0;
        for n in &mut list {
            if n.function {
                end = n.size.map_or(0, |size| n.address + size);
            } else if n.size.is_none() && n.address < end {
                n.size = Some(end - n.address);
            }
        }
        Self { list, wraps }
    }

    /// The name at or before an address, and how far before.
    fn near(&self, address: u64) -> Option<(&Name, u64)> {
        let address = self.wraps.map_or(address, |w| address % w);
        let after = self.list.partition_point(|n| n.address <= address);
        let name = self.list.get(after.checked_sub(1)?)?;
        Some((name, address - name.address))
    }
}

/// A function that ran, or a range of code without a name.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    cpu: String,
    /// Its name's address, or the first instruction that ran.
    start: u64,
    /// The last instruction that ran.
    last: u64,
    name: SharedString,
    /// Different instructions that ran.
    code: u64,
    /// How often its first instruction ran: how often it was called, for a function that does not loop to its start.
    entered: u64,
    /// Instructions run, and those since the mark.
    runs: u64,
    since: u64,
    /// Instructions that had not run before the mark, and the first of them.
    fresh: u64,
    first_fresh: Option<u64>,
}

/// The name a row goes by: where that starts, its size, and whether it is a function.
#[derive(Clone, Copy, PartialEq)]
struct Under {
    start: u64,
    size: Option<u64>,
    function: bool,
}

/// Groups what ran by function. `mark`: what had run when the moment was marked.
fn group(hits: &Hits, mark: Option<&Hits>, names: &HashMap<String, Names>) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let none = Names::default();
    let marked = mark.map(|m| m.list.as_slice()).unwrap_or_default();
    // Both are in order and give a CPU the same number, so one walk finds each instruction's count at the mark.
    let mut before = marked.iter().peekable();
    // The current row's CPU, and the name it goes by.
    let mut current: Option<(u16, Option<Under>)> = None;
    for hit in &hits.list {
        let cpu = &hits.cpus[usize::from(hit.cpu)];
        let place = (hit.cpu, hit.address);
        while before.next_if(|b| (b.cpu, b.address) < place).is_some() {}
        let was = before
            .next_if(|b| (b.cpu, b.address) == place)
            .map_or(0, |b| b.count);

        let gap = rows
            .last()
            .map_or(u64::MAX, |r| hit.address.saturating_sub(r.last));
        // The name this instruction is under, when it reaches this far.
        let named = names
            .get(cpu)
            .unwrap_or(&none)
            .near(hit.address)
            .and_then(|(n, offset)| {
                let under = Under {
                    start: hit.address - offset,
                    size: n.size,
                    function: n.function,
                };
                let goes_on = current == Some((hit.cpu, Some(under))) && gap <= JOIN_NAMED;
                let reaches = match n.size {
                    Some(size) => offset < size,
                    None => offset < JOIN_NAMED || goes_on,
                };
                reaches.then_some((under, &n.name))
            });
        let goes_on = match (current, &named) {
            (Some((c, _)), _) if c != hit.cpu => false,
            // A place named inside a function does not end it.
            (Some((_, Some(now))), Some((next, _))) => {
                now.start == next.start
                    || (now.function
                        && !next.function
                        && now
                            .size
                            .map_or(gap <= JOIN_NAMED, |size| hit.address - now.start < size))
            }
            // Nor does the end of such a place.
            (Some((_, Some(now))), None) => {
                now.size.is_some_and(|size| hit.address - now.start < size)
            }
            (Some((_, None)), None) => gap <= JOIN,
            _ => false,
        };
        if !goes_on {
            current = Some((hit.cpu, named.map(|(under, _)| under)));
            rows.push(Row {
                cpu: cpu.clone(),
                start: named.map_or(hit.address, |(under, _)| under.start),
                last: hit.address,
                name: named.map(|(_, name)| name.clone()).unwrap_or_default(),
                code: 0,
                entered: hit.count,
                runs: 0,
                since: 0,
                fresh: 0,
                first_fresh: None,
            });
        }
        let Some(row) = rows.last_mut() else { continue };
        row.last = hit.address;
        row.code += 1;
        row.runs = row.runs.saturating_add(hit.count);
        if mark.is_some() {
            row.since = row.since.saturating_add(hit.count.saturating_sub(was));
            if was == 0 {
                row.fresh += 1;
                row.first_fresh.get_or_insert(hit.address);
            }
        }
    }
    rows
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Show {
    #[default]
    All,
    /// What ran since the mark.
    Since,
    /// What ran since the mark and never before it.
    New,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Column {
    #[default]
    Address,
    Name,
    Code,
    Entered,
    Runs,
    Since,
    New,
}

impl Column {
    const ALL: [(Column, &'static str, f32, &'static str); 7] = [
        (Column::Address, "Address", 96., "Where it starts"),
        (
            Column::Name,
            "Function",
            0.,
            "The label it is under; code without one is listed as a range",
        ),
        (Column::Code, "Code", 80., "Different instructions that ran"),
        (
            Column::Entered,
            "Entered",
            90.,
            "How often its first instruction ran",
        ),
        (
            Column::Runs,
            "Instructions",
            110.,
            "Instructions run in all",
        ),
        (
            Column::Since,
            "Since Mark",
            110.,
            "Instructions run since the marked moment",
        ),
        (
            Column::New,
            "New",
            80.,
            "Instructions that had not run before the marked moment",
        ),
    ];

    /// Names and addresses count up, numbers down: the most first.
    fn starts_down(self) -> bool {
        !matches!(self, Column::Address | Column::Name)
    }
}

/// What the list shows, and how it is sorted.
#[derive(Clone, Debug, Default, PartialEq)]
struct Look {
    show: Show,
    /// Words that must all be in the CPU, address or name.
    filter: String,
    sort: Column,
    down: bool,
}

/// The rows shown, in order.
fn arrange(rows: &[Row], look: &Look) -> Vec<u32> {
    let filter = look.filter.to_lowercase();
    let words: Vec<&str> = filter.split_whitespace().collect();
    let mut shown: Vec<u32> = (0..rows.len() as u32)
        .filter(|i| {
            let r = &rows[*i as usize];
            let wanted = match look.show {
                Show::All => true,
                Show::Since => r.since > 0,
                Show::New => r.fresh > 0,
            };
            wanted
                && (words.is_empty() || {
                    let text = format!("{} {:08x} {}", r.cpu, r.start, r.name.to_lowercase());
                    words.iter().all(|w| text.contains(w))
                })
        })
        .collect();
    let row = |i: &u32| &rows[*i as usize];
    // The rows are by CPU and address already, and stay so where they are otherwise equal.
    match look.sort {
        Column::Address => {}
        // Those without a name last.
        Column::Name => shown.sort_by_cached_key(|i| {
            let r = row(i);
            (r.name.is_empty(), r.name.to_lowercase())
        }),
        Column::Code => shown.sort_by_key(|i| row(i).code),
        Column::Entered => shown.sort_by_key(|i| row(i).entered),
        Column::Runs => shown.sort_by_key(|i| row(i).runs),
        Column::Since => shown.sort_by_key(|i| row(i).since),
        Column::New => shown.sort_by_key(|i| row(i).fresh),
    }
    if look.down {
        shown.reverse();
    }
    shown
}

/// The rows shown as tab-separated text, for a spreadsheet or a note.
fn as_text(rows: &[Row], shown: &[u32], marked: bool) -> String {
    let mut text = String::from("CPU\tAddress\tLast\tFunction\tCode\tEntered\tInstructions");
    text.push_str(if marked { "\tSince mark\tNew\n" } else { "\n" });
    for r in shown.iter().map(|i| &rows[*i as usize]) {
        text.push_str(&format!(
            "{}\t{:08X}\t{:08X}\t{}\t{}\t{}\t{}",
            r.cpu, r.start, r.last, r.name, r.code, r.entered, r.runs
        ));
        if marked {
            text.push_str(&format!("\t{}\t{}", r.since, r.fresh));
        }
        text.push('\n');
    }
    text
}

// ── Recording ────────────────────────────────────────────────────────────────

enum Ask {
    Mark,
    Stop,
}

#[derive(Default)]
struct Coverage {
    /// The connection and game it was recorded on.
    of: u64,
    game: String,
    /// The trace, while it records; and how to reach what follows it.
    recording: Option<mpsc::UnboundedSender<Ask>>,
    starting: bool,
    hits: Arc<Hits>,
    mark: Option<Arc<Hits>>,
    rows: Arc<Vec<Row>>,
    shown: Arc<Vec<u32>>,
    look: Look,
    /// Counts what is asked of the background, so that an answer overtaken by a later question is left out.
    work: u64,
    error: Option<String>,
    /// The page was drawn since the last reading: hidden, it asks the emulator nothing.
    seen: bool,
}

impl Global for Coverage {}

impl Coverage {
    fn forget(&mut self) {
        self.hits = Arc::default();
        self.mark = None;
        self.rows = Arc::default();
        self.shown = Arc::default();
        self.look.show = Show::All;
        self.work += 1;
        self.error = None;
    }
}

/// The game running, to tell another from it.
fn game(cx: &App) -> String {
    target::description(cx)
        .and_then(|d| d.game.as_ref())
        .map(|g| {
            [&g.sha1, &g.path, &g.serial, &g.title]
                .into_iter()
                .find(|s| !s.is_empty())
                .cloned()
                .unwrap_or_default()
        })
        .unwrap_or_default()
}

fn names(cx: &App) -> HashMap<String, Names> {
    let Some(d) = target::description(cx) else {
        return HashMap::new();
    };
    d.cpus
        .iter()
        .map(|c| {
            let list = labels::labels(cx)
                .into_iter()
                .flat_map(|l| l.in_space(&c.code_space))
                .filter(|l| l.label.kind != Kind::Data)
                .map(|l| Name {
                    address: l.label.address,
                    name: l.label.name.clone().into(),
                    size: l.label.size,
                    function: l.label.kind == Kind::Function,
                })
                .collect();
            let wraps = d
                .spaces
                .iter()
                .find(|s| s.id == c.code_space)
                .filter(|s| s.kind == pb::SpaceKind::Memory as i32 && s.size > 0)
                .map(|s| s.size);
            (c.id.clone(), Names::new(list, wraps))
        })
        .collect()
}

pub fn is_recording(cx: &App) -> bool {
    cx.try_global::<Coverage>()
        .is_some_and(|c| c.recording.is_some())
}

/// Starts recording, from nothing: Record, and Clear while it records.
fn start(cx: &mut App) {
    let Some(cdp) = target::connection(cx) else {
        return;
    };
    let (of, game) = (target::generation(cx), game(cx));
    let cpus = target::description(cx)
        .map(|d| d.cpus.iter().map(|c| c.id.clone()).collect())
        .unwrap_or_default();
    let c = cx.default_global::<Coverage>();
    if c.starting {
        return;
    }
    c.forget();
    // Listed in the emulator's order.
    c.hits = Arc::new(Hits {
        cpus,
        list: Vec::new(),
    });
    c.starting = true;
    // What followed the last trace ends with its sender.
    c.recording = None;
    (c.of, c.game) = (of, game);
    let client = cdp.clone();
    let started = cdp::run(async move {
        client
            .trace_client()
            .start(pb::StartTraceRequest {
                kind: pb::TraceKind::Execution as i32,
                ..Default::default()
            })
            .await
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let started = started.await;
        let asked = cx.update(|cx| {
            let same = target::generation(cx) == of;
            let c = cx.default_global::<Coverage>();
            c.starting = false;
            cx.refresh_windows();
            if !same {
                return None;
            }
            let c = cx.default_global::<Coverage>();
            match started {
                Ok(Ok(reply)) => {
                    let (tx, rx) = mpsc::unbounded();
                    c.recording = Some(tx);
                    Some((reply.into_inner().id, rx))
                }
                Ok(Err(e)) => {
                    c.error = Some(format!("Could not record: {}", cdp::describe(&e)));
                    None
                }
                Err(e) => {
                    c.error = Some(e);
                    None
                }
            }
        });
        if let Some((id, asked)) = asked {
            follow(cdp, id, of, asked, cx).await;
        }
    })
    .detach();
    cx.refresh_windows();
}

/// Reads the counts of the trace `id` while it records, and does what is asked of it. Ends with the recording.
async fn follow(
    cdp: cdp::Cdp,
    id: String,
    of: u64,
    mut asked: mpsc::UnboundedReceiver<Ask>,
    cx: &mut AsyncApp,
) {
    use futures::future::{Either, select};
    let mut wait = LOOK;
    loop {
        let timer = cx.background_executor().timer(wait);
        let ask = match select(asked.next(), Box::pin(timer)).await {
            // Started again, or cleared away.
            Either::Left((None, _)) => return,
            Either::Left((ask, _)) => ask,
            Either::Right(_) => None,
        };
        enum Next {
            Read,
            Wait,
            Again,
            End,
        }
        let next = cx.update(|cx| {
            let game = game(cx);
            let connected = target::is_connected(cx) && target::generation(cx) == of;
            let ours = asked_by(&asked, cx);
            let c = cx.default_global::<Coverage>();
            if !connected || !ours {
                if ours {
                    c.recording = None;
                }
                Next::End
            } else if c.game != game {
                Next::Again
            } else if ask.is_some() || std::mem::take(&mut c.seen) {
                Next::Read
            } else {
                Next::Wait
            }
        });
        match next {
            Next::End => return,
            Next::Wait => {
                wait = LOOK;
                continue;
            }
            // Another game's code: what the last one ran says nothing about it.
            Next::Again => {
                cx.update(start);
                return;
            }
            Next::Read => {}
        }
        let begun = std::time::Instant::now();
        let stop = matches!(ask, Some(Ask::Stop));
        let (client, trace) = (cdp.clone(), id.clone());
        let read = cdp::run(async move {
            if stop {
                client
                    .trace_client()
                    .stop(pb::StopTraceRequest { id: trace.clone() })
                    .await?;
            }
            client
                .trace_client()
                .coverage(pb::CoverageRequest { id: trace })
                .await
        })
        .await;
        let entries = match read {
            Ok(Ok(reply)) => reply.into_inner().entries,
            failed => {
                let error = match failed {
                    Ok(Err(e)) => cdp::describe(&e),
                    Err(e) => e,
                    Ok(Ok(_)) => return,
                };
                cx.update(|cx| {
                    if asked_by(&asked, cx) {
                        let c = cx.default_global::<Coverage>();
                        c.recording = None;
                        // The emulator records one thing at a time.
                        c.error = Some(format!(
                            "The recording ended: {error} (an Access Trace started meanwhile ends it)."
                        ));
                        cx.refresh_windows();
                    }
                });
                return;
            }
        };
        let cpus = cx.update(|cx| cx.default_global::<Coverage>().hits.cpus.clone());
        let hits = cx
            .background_executor()
            .spawn(async move { Arc::new(Hits::new(entries, cpus)) })
            .await;
        let grouped = cx.update(|cx| {
            if !asked_by(&asked, cx) {
                return None;
            }
            let c = cx.default_global::<Coverage>();
            c.hits = hits.clone();
            if matches!(ask, Some(Ask::Mark)) {
                c.mark = Some(hits);
                c.look.show = Show::New;
            }
            if stop {
                c.recording = None;
            }
            Some(regroup(cx))
        });
        let Some(grouped) = grouped else { return };
        grouped.await;
        if stop {
            return;
        }
        wait = (begun.elapsed() * 4).clamp(POLL, LONGEST_POLL);
    }
}

/// Whether the recording is still the one this listens for.
fn asked_by(asked: &mpsc::UnboundedReceiver<Ask>, cx: &App) -> bool {
    cx.try_global::<Coverage>()
        .and_then(|c| c.recording.as_ref())
        .is_some_and(|tx| tx.is_connected_to(asked))
}

fn ask(ask: Ask, cx: &mut App) {
    if let Some(tx) = &cx.default_global::<Coverage>().recording {
        let _ = tx.unbounded_send(ask);
    }
}

/// Marks this moment: what runs from now on is told apart.
pub fn mark(cx: &mut App) {
    ask(Ask::Mark, cx);
}

/// Record and Stop; Clear while it records starts again from nothing.
fn clear(cx: &mut App) {
    if is_recording(cx) {
        start(cx);
    } else {
        cx.default_global::<Coverage>().forget();
        cx.refresh_windows();
    }
}

/// Groups the counts again: new ones, or other names for them.
fn regroup(cx: &mut App) -> gpui_kit::Task<()> {
    let names = names(cx);
    let c = cx.default_global::<Coverage>();
    c.work += 1;
    let (work, hits, mark, look) = (c.work, c.hits.clone(), c.mark.clone(), c.look.clone());
    let made = cx.background_executor().spawn(async move {
        let rows = group(&hits, mark.as_deref(), &names);
        let shown = arrange(&rows, &look);
        (Arc::new(rows), Arc::new(shown), look)
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let (rows, shown, look) = made.await;
        cx.update(|cx| {
            let c = cx.default_global::<Coverage>();
            if c.work != work {
                return;
            }
            c.rows = rows;
            c.shown = shown;
            let changed = c.look != look;
            cx.refresh_windows();
            if changed {
                rearrange(cx);
            }
        });
    })
}

/// Sorts and filters again, after `look` changed.
fn rearrange(cx: &mut App) {
    let c = cx.default_global::<Coverage>();
    let (rows, look) = (c.rows.clone(), c.look.clone());
    let made = cx.background_executor().spawn(async move {
        let shown = arrange(&rows, &look);
        (rows, look, shown)
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let (rows, look, shown) = made.await;
        cx.update(|cx| {
            let c = cx.default_global::<Coverage>();
            // Overtaken by other rows (arranged by the look they found) or another look.
            if Arc::ptr_eq(&c.rows, &rows) && c.look == look {
                c.shown = Arc::new(shown);
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

fn change_look(cx: &mut App, change: impl FnOnce(&mut Look)) {
    let c = cx.default_global::<Coverage>();
    let before = c.look.clone();
    change(&mut c.look);
    if c.look != before {
        rearrange(cx);
        cx.refresh_windows();
    }
}

fn copy(cx: &mut App) {
    let c = cx.default_global::<Coverage>();
    let (rows, shown, marked) = (c.rows.clone(), c.shown.clone(), c.mark.is_some());
    let made = cx
        .background_executor()
        .spawn(async move { as_text(&rows, &shown, marked) });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let text = made.await;
        cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(text)));
    })
    .detach();
}

// ── The page ─────────────────────────────────────────────────────────────────

pub struct CoveragePage {
    focus: FocusHandle,
    filter: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

impl CoveragePage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = cx
            .try_global::<Coverage>()
            .map(|c| c.look.filter.clone())
            .unwrap_or_default();
        let filter = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("Filter by name, address or CPU…");
            s.set_value(text, window, cx);
            s
        });
        let typed = cx.subscribe(&filter, |_, input, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                change_look(cx, |l| l.filter = text);
            }
        });
        // A name given in Disassembly shows here too, also once the recording is over.
        let named = cx.observe_global::<labels::Labels>(|_, cx| {
            if cx
                .try_global::<Coverage>()
                .is_some_and(|c| !c.hits.list.is_empty())
            {
                regroup(cx).detach();
            }
        });
        Self {
            focus: cx.focus_handle(),
            filter,
            _subscriptions: [typed, named],
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let c = cx.default_global::<Coverage>();
        let (recording, starting, any, marked, show) = (
            c.recording.is_some(),
            c.starting,
            !c.hits.list.is_empty(),
            c.mark.is_some(),
            c.look.show,
        );
        let total = c.hits.list.len() as u64;
        let (shown, rows) = (c.shown.len() as u64, c.rows.len() as u64);
        let what = |label: &'static str, tip: &'static str, value: Show, enabled: bool| {
            tool(
                format!("coverage-show-{value:?}"),
                match value {
                    Show::All => icons::COVERAGE,
                    Show::Since => icons::BOOKMARK,
                    Show::New => icons::FILTER,
                },
                Some(label.into()),
                enabled,
                show == value,
            )
            .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
            .when(enabled, |d| {
                d.on_click(move |_, _, cx| change_look(cx, |l| l.show = value))
            })
        };
        let bar = page::toolbar()
            .child(if recording {
                tool(
                    "coverage-stop",
                    icons::DEBUG_STOP,
                    Some("Stop".into()),
                    true,
                    true,
                )
                .on_click(|_, _, cx| ask(Ask::Stop, cx))
            } else {
                tool(
                    "coverage-record",
                    icons::RECORD,
                    Some("Record".into()),
                    !starting,
                    true,
                )
                .on_click(|_, _, cx| start(cx))
            })
            .child(
                tool(
                    "coverage-mark",
                    icons::BOOKMARK,
                    Some("Mark".into()),
                    recording,
                    false,
                )
                .tooltip(|w, cx| {
                    Tooltip::new("Mark this moment: what runs from now on is told apart")
                        .build(w, cx)
                })
                .when(recording, |d| d.on_click(|_, _, cx| mark(cx))),
            )
            .child(
                tool(
                    "coverage-clear",
                    icons::CLEAR_ALL,
                    Some("Clear".into()),
                    any,
                    false,
                )
                .when(any, |d| d.on_click(|_, _, cx| clear(cx))),
            )
            .child(div().w(px(8.)))
            .child(what("All", "Everything that ran", Show::All, any))
            .child(what(
                "Since Mark",
                "What ran since the marked moment",
                Show::Since,
                marked,
            ))
            .child(what(
                "New Since Mark",
                "What ran since the marked moment and never before it",
                Show::New,
                marked,
            ))
            .child(
                div()
                    .w(px(220.))
                    .child(Input::new(&self.filter).small().cleanable(true)),
            )
            .child(
                tool("coverage-copy", icons::COPY, None, shown > 0, false)
                    .tooltip(|w, cx| {
                        Tooltip::new("Copy the list as text (tab-separated)").build(w, cx)
                    })
                    .when(shown > 0, |d| d.on_click(|_: &ClickEvent, _, cx| copy(cx))),
            );
        let state = if starting {
            "Starting…".to_owned()
        } else if !any && recording {
            "Recording…".to_owned()
        } else if any {
            let list = if shown == rows {
                format!("{} places", thousands(rows))
            } else {
                format!("{} of {} places", thousands(shown), thousands(rows))
            };
            format!(
                "{}{list} · {} instructions",
                if recording { "Recording · " } else { "" },
                thousands(total)
            )
        } else {
            String::new()
        };
        // On a line of its own: beside the tools it would jump there and back as they change.
        div().flex_none().child(bar).when(!state.is_empty(), |d| {
            d.child(page::muted(state).px(px(18.)).py(px(6.)))
        })
    }

    fn table(&self, cx: &mut Context<Self>) -> gpui_kit::Div {
        let c = cx.default_global::<Coverage>();
        let (rows, shown, look, marked) = (
            c.rows.clone(),
            c.shown.clone(),
            c.look.clone(),
            c.mark.is_some(),
        );
        let columns: Vec<_> = Column::ALL
            .into_iter()
            .filter(|(c, ..)| marked || !matches!(c, Column::Since | Column::New))
            .collect();
        // A cell as wide as its column; the name takes what is left. Numbers stand to the right.
        fn cell(column: Column, width: f32) -> gpui_kit::Div {
            div()
                .px(px(6.))
                .truncate()
                .map(|d| {
                    if width > 0. {
                        d.flex_none().w(px(width))
                    } else {
                        d.flex_1().min_w(px(120.))
                    }
                })
                .when(column.starts_down(), |d| d.text_right())
        }
        let mut head = div()
            .flex()
            .flex_none()
            .h(px(26.))
            .items_center()
            .px(px(12.))
            .border_b_1()
            .border_color(theme::widget_border())
            .text_size(px(12.))
            .text_color(theme::description_foreground())
            .child(div().w(px(60.)).px(px(6.)).child("CPU"));
        for (column, title, width, tip) in columns.iter().copied() {
            let sorted = look.sort == column;
            let arrow = if !sorted {
                ""
            } else if look.down {
                " ↓"
            } else {
                " ↑"
            };
            head = head.child(
                cell(column, width)
                    .id(SharedString::from(format!("coverage-by-{column:?}")))
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::foreground()))
                    .when(sorted, |d| d.text_color(theme::foreground()))
                    .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
                    .child(format!("{title}{arrow}"))
                    .on_click(move |_, _, cx| {
                        change_look(cx, |l| {
                            l.down = if l.sort == column {
                                !l.down
                            } else {
                                column.starts_down()
                            };
                            l.sort = column;
                        })
                    }),
            );
        }
        let new_only = look.show == Show::New;
        let count = shown.len();
        let list = uniform_list("coverage-rows", count, move |range, _, _| {
            range
                .filter_map(|at| Some((at, rows.get(*shown.get(at)? as usize)?)))
                .map(|(at, r)| {
                    // Of what is new in a function, the first of it.
                    let go = r.first_fresh.filter(|_| new_only).unwrap_or(r.start);
                    let cpu = r.cpu.clone();
                    let mut row = div()
                        .id(("coverage-row", at))
                        .w_full()
                        .flex()
                        .h(px(ROW))
                        .items_center()
                        .px(px(12.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::list_hover()))
                        .child(
                            div()
                                .w(px(60.))
                                .px(px(6.))
                                .text_color(theme::description_foreground())
                                .child(r.cpu.clone()),
                        );
                    for (column, _, width, _) in columns.iter().copied() {
                        let cell = cell(column, width);
                        row = row.child(match column {
                            Column::Address => cell
                                .text_color(theme::text_link())
                                .child(format!("{go:08X}")),
                            Column::Name if r.name.is_empty() => cell
                                .text_color(theme::description_foreground())
                                .child(format!("{:08X} to {:08X}", r.start, r.last)),
                            Column::Name if go > r.start => {
                                cell.child(format!("{}+0x{:x}", r.name, go - r.start))
                            }
                            Column::Name => cell.child(r.name.clone()),
                            Column::Code => cell.child(thousands(r.code)),
                            Column::Entered => cell.child(thousands(r.entered)),
                            Column::Runs => cell.child(thousands(r.runs)),
                            Column::Since => cell.child(thousands(r.since)),
                            Column::New => cell
                                .when(r.fresh > 0, |d| d.text_color(rgb(0x89d185)))
                                .when(r.fresh == 0, |d| {
                                    d.text_color(theme::description_foreground())
                                })
                                .child(if r.fresh == r.code {
                                    "all".to_owned()
                                } else {
                                    thousands(r.fresh)
                                }),
                        });
                    }
                    row.on_click(move |_, window, cx| {
                        super::disassembly::show(&cpu, go, window, cx)
                    })
                })
                .collect()
        })
        .flex_1()
        .min_h_0();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .font_family(theme::MONO_FONT)
            .text_size(px(12.5))
            .child(head.font_family(theme::UI_FONT))
            .child(list)
    }
}

impl Focusable for CoveragePage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for CoveragePage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = div()
            .id("code-coverage")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::editor_bg());
        if !target::is_connected(cx) {
            return body.child(no_emulator::page(
                "Code Coverage records which functions of a game run. Start an emulator to record it.",
            ));
        }
        if !target::has_capability(cx, CAPABILITY) {
            return body.child(page::empty(
                icons::COVERAGE,
                "This emulator does not record which code runs.",
                None,
            ));
        }
        let (of, now) = (target::generation(cx), game(cx));
        let c = cx.default_global::<Coverage>();
        if c.of != of && !c.starting {
            // Another run of an emulator: its code may be anywhere.
            c.recording = None;
            c.forget();
            c.of = of;
        }
        c.seen = true;
        let (any, recording, listed) = (
            !c.hits.list.is_empty(),
            c.recording.is_some(),
            !c.shown.is_empty(),
        );
        let (error, filtered, show) = (
            c.error.clone(),
            !c.look.filter.trim().is_empty(),
            c.look.show,
        );
        let other_game = any && !recording && c.game != now;
        let note = |text: SharedString| {
            page::muted(text)
                .px(px(12.))
                .pt(px(8.))
                .line_height(relative(1.5))
        };
        body.child(self.toolbar(cx))
            .when_some(error, |d, e| {
                d.child(note(e.into()).text_color(rgb(0xf48771)))
            })
            .when(other_game, |d| {
                d.child(note(
                    "This was recorded in the game before this one: Record to see this one's code."
                        .into(),
                ))
            })
            .when(any, |d| {
                d.child(self.table(cx).when(!listed, |d| d.flex_none().h(px(26.))))
            })
            .when(any && !listed, |d| {
                d.child(
                    note(
                        if filtered {
                            "Nothing here has these words."
                        } else if show == Show::New {
                            "Nothing new ran since the mark yet. Do in the game what you want to find."
                        } else {
                            "Nothing ran since the mark yet."
                        }
                        .into(),
                    )
                    .pb(px(24.)),
                )
            })
            .when(!any && !recording, |d| {
                d.child(page::empty(
                    icons::COVERAGE,
                    "Record, and play: every function that runs is listed, with how often. To find what runs when \
                     you press jump, play without jumping for a while, press Mark, jump once, and see New Since \
                     Mark. The game runs slower while it is recorded.",
                    None,
                ))
            })
            .when(!any && recording, |d| {
                d.child(page::empty(icons::COVERAGE, "Nothing ran yet.", None))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(list: &[(&str, u64, u64)]) -> Hits {
        let entries = list
            .iter()
            .map(|(cpu, address, count)| pb::CoverageEntry {
                cpu: (*cpu).into(),
                address: *address,
                count: *count,
            })
            .collect();
        Hits::new(entries, vec!["a".into(), "b".into()])
    }

    fn named(list: &[(u64, &str, Option<u64>, bool)]) -> HashMap<String, Names> {
        let list = list
            .iter()
            .map(|(address, name, size, function)| Name {
                address: *address,
                name: (*name).to_owned().into(),
                size: *size,
                function: *function,
            })
            .collect();
        HashMap::from([("a".to_owned(), Names::new(list, None))])
    }

    fn places(rows: &[Row]) -> Vec<(&str, u64, u64)> {
        rows.iter()
            .map(|r| (r.name.as_ref(), r.start, r.code))
            .collect()
    }

    #[test]
    fn code_is_grouped_by_function_or_as_ranges() {
        let h = hits(&[
            // Out of order, as a map may give them.
            ("b", 0x100, 1),
            ("a", 0x104, 5),
            ("a", 0x100, 2),
            // A place named inside the function, and more of the function after it.
            ("a", 0x110, 5),
            ("a", 0x11c, 1),
            // Past its size: no name.
            ("a", 0x200, 1),
            ("a", 0x230, 1),
            ("a", 0x300, 1),
            // A function without a size goes on while its code does.
            ("a", 0x1000, 1),
            ("a", 0x1100, 1),
            ("a", 0x12f0, 1),
            ("a", 0x9000, 1),
            ("a", 0x9001, 0),
        ]);
        let names = named(&[
            (0x100, "main", Some(0x40), true),
            (0x110, "loop", None, false),
            (0x1000, "update", None, true),
        ]);
        assert_eq!(
            places(&group(&h, None, &names)),
            [
                ("main", 0x100, 4),
                ("", 0x200, 2),
                ("", 0x300, 1),
                ("update", 0x1000, 3),
                ("", 0x9000, 1),
                ("", 0x100, 1),
            ]
        );
        let main = &group(&h, None, &names)[0];
        assert_eq!((main.entered, main.runs, main.last), (2, 13, 0x11c));
    }

    #[test]
    fn labels_name_every_mirror_of_their_memory() {
        let mut names = named(&[(0x100, "f", None, true)]);
        names.get_mut("a").unwrap().wraps = Some(0x1000);
        let rows = group(&hits(&[("a", 0x8000_0104, 1)]), None, &names);
        assert_eq!(places(&rows), [("f", 0x8000_0100, 1)]);
    }

    #[test]
    fn a_mark_tells_new_code_from_code_that_ran_again() {
        let names = named(&[
            (0x100, "idle", None, true),
            (0x800, "jump", None, true),
            (0xc00, "input", None, true),
        ]);
        let before = hits(&[("a", 0x100, 10), ("a", 0xc00, 4), ("a", 0xc08, 4)]);
        let after = Hits::new(
            [
                (0x100, 10),
                (0x800, 1),
                (0x804, 1),
                (0xc00, 6),
                (0xc04, 1),
                (0xc08, 5),
            ]
            .map(|(address, count)| pb::CoverageEntry {
                cpu: "a".into(),
                address,
                count,
            })
            .to_vec(),
            before.cpus.clone(),
        );
        let rows = group(&after, Some(&before), &names);
        let of = |show, filter: &str| -> Vec<&str> {
            let look = Look {
                show,
                filter: filter.into(),
                ..Default::default()
            };
            arrange(&rows, &look)
                .into_iter()
                .map(|i| rows[i as usize].name.as_ref())
                .collect()
        };
        assert_eq!(of(Show::All, ""), ["idle", "jump", "input"]);
        assert_eq!(of(Show::Since, ""), ["jump", "input"]);
        assert_eq!(of(Show::New, "A 0800"), ["jump"]);
        let input = &rows[2];
        assert_eq!((input.since, input.fresh), (4, 1));
        assert_eq!(input.first_fresh, Some(0xc04));
        let text = as_text(&rows, &arrange(&rows, &Look::default()), true);
        assert_eq!(
            text.lines().nth(2),
            Some("a\t00000800\t00000804\tjump\t2\t1\t2\t2\t2")
        );
    }

    #[test]
    fn sorts_by_any_column() {
        let names = named(&[(0x100, "b", None, true), (0x400, "A", None, true)]);
        let rows = group(
            &hits(&[("a", 0x100, 1), ("a", 0x400, 9), ("a", 0x4000, 5)]),
            None,
            &names,
        );
        let by = |sort, down| {
            arrange(
                &rows,
                &Look {
                    sort,
                    down,
                    ..Default::default()
                },
            )
        };
        assert_eq!(by(Column::Address, false), [0, 1, 2]);
        assert_eq!(by(Column::Address, true), [2, 1, 0]);
        assert_eq!(by(Column::Name, false), [1, 0, 2]);
        assert_eq!(by(Column::Runs, true), [1, 2, 0]);
    }

    #[test]
    fn a_big_result_is_grouped_quickly() {
        let entries = (0..400_000u64)
            .map(|i| pb::CoverageEntry {
                cpu: "a".into(),
                address: i * 4 + (i / 50) * 0x100,
                count: i % 7 + 1,
            })
            .collect();
        let begun = std::time::Instant::now();
        let h = Hits::new(entries, Vec::new());
        let rows = group(&h, Some(&h), &HashMap::new());
        assert_eq!(rows.len(), 8_000);
        assert_eq!(arrange(&rows, &Look::default()).len(), 8_000);
        // Unoptimised, on a busy machine.
        assert!(begun.elapsed() < Duration::from_secs(20));
    }

    #[gpui_kit::test]
    fn records_marks_and_stops_with_an_emulator(cx: &mut gpui_kit::TestAppContext) {
        let server = super::super::fake::Server::start();
        server.attach(cx);
        cx.update(|cx| {
            assert!(target::has_capability(cx, CAPABILITY));
            let idle = labels::Label {
                space: "cpu".into(),
                address: 0x100,
                name: "idle".into(),
                kind: Kind::Function,
                size: None,
                detail: String::new(),
            };
            labels::update(cx, |l| l.set("t", labels::Layer::User, "t", vec![idle]));
            start(cx);
        });
        server.wait(cx, "the recording", |cx| is_recording(cx));
        server.run_code(&[(0x100, 5), (0x104, 5)]);
        // Read because the page is seen, not otherwise.
        let listed = |cx: &App| -> Vec<(String, u64, u64)> {
            let c = cx.global::<Coverage>();
            c.shown
                .iter()
                .map(|i| &c.rows[*i as usize])
                .map(|r| (r.name.to_string(), r.start, r.runs))
                .collect()
        };
        for _ in 0..20 {
            cx.executor().advance_clock(POLL);
            cx.run_until_parked();
        }
        assert_eq!(server.coverage_reads(), 0);
        server.wait(cx, "the first counts", |cx| {
            cx.global_mut::<Coverage>().seen = true;
            listed(cx) == [("idle".to_owned(), 0x100, 10)]
        });
        cx.update(mark);
        server.wait(cx, "the mark", |cx| cx.global::<Coverage>().mark.is_some());
        assert_eq!(cx.update(|cx| listed(cx)), []);
        server.run_code(&[(0x100, 1), (0x900, 2)]);
        cx.update(|cx| ask(Ask::Stop, cx));
        server.wait(cx, "what is new, and the end", |cx| {
            !is_recording(cx) && listed(cx) == [(String::new(), 0x900, 2)]
        });
        cx.update(|cx| change_look(cx, |l| l.show = Show::Since));
        server.wait(cx, "all since the mark", |cx| listed(cx).len() == 2);

        // A recording another trace ends says so.
        cx.update(start);
        server.wait(cx, "another recording", |cx| is_recording(cx));
        server.lose_trace();
        server.wait(cx, "the end of it", |cx| {
            cx.global_mut::<Coverage>().seen = true;
            !is_recording(cx)
        });
        cx.update(|cx| assert!(cx.global::<Coverage>().error.is_some()));
        // Another game starts it again from nothing.
        cx.update(start);
        server.wait(cx, "a third recording", |cx| is_recording(cx));
        server.run_code(&[(0x100, 5)]);
        server.wait(cx, "its counts", |cx| {
            cx.global_mut::<Coverage>().seen = true;
            !listed(cx).is_empty()
        });
        let before = server.traces();
        server.put_in("B.nds");
        server.wait(cx, "a recording of the other game", |cx| {
            server.traces() == before + 1 && is_recording(cx) && listed(cx).is_empty()
        });
    }
}
