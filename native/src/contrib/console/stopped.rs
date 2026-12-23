//! Where the game stopped, for the chat's card and for Ask Claude Why: the reason, the code there, the registers
//! that code uses and who called it. It is read once for each stop and step, all of it together, so what is shown
//! (and sent to Claude) is of one moment.

use std::{collections::HashMap, fmt::Write as _};

use gpui_kit::{App, Global};

use super::{
    ai_code::{around, label_exactly, listing, name_at},
    ai_studio, breakpoints,
    cdp::{self, pb},
    disassembly::has_capability,
    registers, target, test_runner, value_hex,
};
use crate::platform::{
    commands::{self, Command},
    menus::{self, MenuEntry},
};

/// The instructions shown before the one it stopped at, and from it on.
const BEFORE: u32 = 4;
const FROM: u32 = 6;
/// The callers named.
const CALLERS: usize = 6;

type Values = HashMap<String, pb::Value>;
/// The connection and the pause (or step) in it.
type Key = (u64, u64);

struct Stop {
    cpu: String,
    space: String,
    pc: u64,
    pause: pb::PauseInfo,
    code: Vec<pb::Instruction>,
    values: Values,
    /// The registers at the stop before.
    before: Option<Values>,
    frames: Vec<pb::StackFrame>,
}

#[derive(Default)]
struct Stops {
    seen: Option<Key>,
    stop: Option<Stop>,
    /// The registers last read, by connection and CPU: a stop's are compared with them.
    last: Option<(u64, String, Values)>,
    /// It stopped by itself (a breakpoint…) and was at most stepped since; not a pause someone asked for.
    broke: bool,
    dismissed: bool,
}

impl Global for Stops {}

/// One register as the card shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Register {
    pub name: String,
    pub value: String,
    pub changed: bool,
}

/// A stop in words.
pub struct Stopped {
    /// "Breakpoint", "Watchpoint"…
    pub title: &'static str,
    pub cpu: String,
    pub pc: u64,
    /// "main+0x10", when a label is near.
    pub place: Option<String>,
    /// What was accessed, the breakpoint's condition, the emulator's message.
    pub detail: String,
    /// The code there as a listing, and which of its lines runs next.
    pub code: String,
    pub line: Option<usize>,
    /// The registers the code there names, else all of the first group.
    pub registers: Vec<Register>,
    /// Every register of the first group.
    pub all: Vec<Register>,
    /// The functions it was called from, the nearest first.
    pub callers: Vec<String>,
}

fn reason(pause: &pb::PauseInfo) -> pb::PauseReason {
    pb::PauseReason::try_from(pause.reason).unwrap_or(pb::PauseReason::Unspecified)
}

/// Whether the game stopped by itself; None for what goes on from the stop before (a step, a pause read again).
fn broke(reason: pb::PauseReason) -> Option<bool> {
    use pb::PauseReason as R;
    match reason {
        R::Breakpoint | R::Watchpoint | R::Exception | R::RunTo => Some(true),
        R::Step | R::Unspecified => None,
        R::Requested | R::FrameAdvance | R::GameLoaded => Some(false),
    }
}

pub fn register(cx: &mut App) {
    cx.default_global::<Stops>();
    cx.observe_global::<target::Console>(follow).detach();
    commands::register(
        cx,
        Command::new(
            "console.askWhyStopped",
            "Ask Claude Why the Game Stopped",
            |window, cx| {
                if let Some(stop) = now(cx) {
                    ai_studio::ask_claude(stop.message(None), window, cx);
                }
            },
        )
        .category("Run")
        .enabled(target::is_paused),
    );
    menus::register(
        cx,
        MenuEntry::new("run", "2_execution", 8., "console.askWhyStopped"),
    );
}

/// The pause now, unless a code test run made it: that one is the test's, not a stop to look at.
fn current(cx: &App) -> Option<(Key, pb::PauseInfo)> {
    if cx.try_global::<test_runner::Running>().is_some_and(|r| r.0) {
        return None;
    }
    let pause = target::console(cx)?.paused.clone()?;
    Some(((target::generation(cx), target::console(cx)?.pauses), pause))
}

/// Reads the stop when there is a new one, and forgets it when the game runs.
fn follow(cx: &mut App) {
    let Some((key, pause)) = current(cx) else {
        if cx.global::<Stops>().seen.is_some() {
            let s = cx.global_mut::<Stops>();
            s.seen = None;
            s.stop = None;
            s.dismissed = false;
            cx.refresh_windows();
        }
        return;
    };
    if cx.global::<Stops>().seen == Some(key) || target::description(cx).is_none() {
        return;
    }
    let s = cx.global_mut::<Stops>();
    s.seen = Some(key);
    if let Some(broke) = broke(reason(&pause)) {
        s.broke = broke;
    }
    let (Some(cpu), Some(cdp)) = (target::step_cpu(cx), target::connection(cx)) else {
        return;
    };
    let Some(space) = target::description(cx)
        .and_then(|d| d.cpus.iter().find(|c| c.id == cpu))
        .map(|c| c.code_space.clone())
    else {
        return;
    };
    let pc = pause.pcs.get(&cpu).copied();
    let calls = has_capability(cx, "call-stack", Some(&cpu));
    cx.spawn(async move |cx| {
        let (client, id) = (cdp.clone(), cpu.clone());
        // What cannot be read is left out: the rest of the stop is still worth showing.
        let values = cdp::run(async move {
            client
                .registers_client()
                .read(pb::ReadRegistersRequest {
                    cpu: id,
                    groups: vec![],
                })
                .await
        })
        .await
        .ok()
        .and_then(Result::ok)
        .map(|r| r.into_inner().values)
        .unwrap_or_default();
        let code = match pc {
            Some(pc) => around(cx, &cpu, &space, pc, BEFORE, FROM)
                .await
                .unwrap_or_default(),
            None => Vec::new(),
        };
        let mut frames = Vec::new();
        if calls {
            let id = cpu.clone();
            let read = cdp::run(async move {
                cdp.threads_client()
                    .call_stack(pb::CallStackRequest {
                        cpu: id,
                        thread: String::new(),
                    })
                    .await
            });
            if let Ok(Ok(r)) = read.await {
                frames = r.into_inner().frames;
            }
        }
        cx.update(|cx| {
            // It ran or was stepped meanwhile: that stop is read on its own.
            if cx.global::<Stops>().seen != Some(key) {
                return;
            }
            let s = cx.global_mut::<Stops>();
            let before = s
                .last
                .replace((key.0, cpu.clone(), values.clone()))
                .filter(|(of, last, _)| *of == key.0 && *last == cpu)
                .map(|l| l.2);
            s.stop = Some(Stop {
                cpu,
                space,
                pc: pc.unwrap_or_default(),
                pause,
                code,
                values,
                before,
                frames,
            });
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Closes the card until the game runs and stops again.
pub fn dismiss(cx: &mut App) {
    cx.default_global::<Stops>().dismissed = true;
    cx.refresh_windows();
}

/// The stop to show: one the game made itself, not dismissed.
pub fn shown(cx: &App) -> Option<Stopped> {
    let s = cx.try_global::<Stops>()?;
    if !s.broke || s.dismissed {
        return None;
    }
    now(cx)
}

/// Where the game is stopped, for whatever reason, once it is read.
pub fn now(cx: &App) -> Option<Stopped> {
    use pb::PauseReason as R;
    let s = cx.try_global::<Stops>()?.stop.as_ref()?;
    let c = target::console(cx)?;
    c.paused.as_ref()?;
    let cpu = target::description(cx)?
        .cpus
        .iter()
        .find(|c| c.id == s.cpu)?;
    let title = match reason(&s.pause) {
        R::Breakpoint => "Breakpoint",
        R::Watchpoint => "Watchpoint",
        R::Exception => "Exception",
        R::Step => "Step",
        R::RunTo => "Run to Here",
        _ => "Paused",
    };
    let hit = s
        .pause
        .breakpoint_id
        .and_then(|id| c.breakpoints.iter().find(|b| b.id == id));
    let mut detail: Vec<String> = Vec::new();
    detail.extend(s.pause.access.as_ref().map(|a| access(cx, a)));
    if let Some(b) = hit {
        detail.extend(Some(b.label.clone()).filter(|l| !l.is_empty()));
        detail.extend(Some(breakpoints::details(b)).filter(|d| !d.is_empty()));
    }
    detail.extend(Some(s.pause.message.clone()).filter(|m| !m.is_empty()));

    let line = s.code.iter().position(|i| i.address == s.pc).map(|n| {
        // Labels are lines of their own.
        listing(cx, &s.space, &s.code[..n]).lines().count()
            + usize::from(label_exactly(cx, &s.space, s.pc).is_some())
    });
    let named: Vec<String> = s
        .code
        .iter()
        .flat_map(|i| words(&i.operands).map(str::to_ascii_lowercase))
        .collect();
    let every = || cpu.register_groups.iter().flat_map(|g| &g.registers);
    let used: Vec<Register> = every()
        // MIPS's zero says nothing.
        .filter(|r| r.kind != pb::RegisterKind::ProgramCounter as i32 && r.name != "zero")
        .filter(|r| is_named(r, &named))
        .filter_map(|r| value(r, s))
        .collect();
    let all: Vec<Register> = cpu
        .register_groups
        .first()
        .into_iter()
        .flat_map(|g| &g.registers)
        .filter_map(|r| value(r, s))
        .collect();
    let callers = s
        .frames
        .iter()
        .skip(1)
        .take(CALLERS)
        .map(|f| {
            let name = name_at(cx, &s.space, f.pc)
                .or_else(|| Some(f.function_name.clone()).filter(|n| !n.is_empty()));
            match name {
                Some(n) => format!("{:08X} {n}", f.pc),
                None => format!("{:08X}", f.pc),
            }
        })
        .collect();
    Some(Stopped {
        title,
        cpu: s.cpu.clone(),
        pc: s.pc,
        place: name_at(cx, &s.space, s.pc),
        detail: detail.join(" \u{b7} "),
        code: listing(cx, &s.space, &s.code),
        line,
        registers: if used.is_empty() { all.clone() } else { used },
        all,
        callers,
    })
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .filter(|w| !w.is_empty())
}

fn is_named(r: &pb::Register, named: &[String]) -> bool {
    [&r.id, &r.name]
        .into_iter()
        .chain(&r.aliases)
        .any(|n| named.contains(&n.trim_start_matches('$').to_ascii_lowercase()))
}

/// "wrote 0x63 to 00200010 lives".
fn access(cx: &App, a: &pb::MemoryAccess) -> String {
    let at = a.address.clone().unwrap_or_default();
    let what = a
        .value
        .as_ref()
        .map(|v| {
            let hex = value_hex(v, a.length.clamp(1, 16) * 8);
            let short = hex.trim_start_matches('0');
            format!(" 0x{}", if short.is_empty() { "0" } else { short })
        })
        .unwrap_or_default();
    let name = name_at(cx, &at.space, at.address)
        .map(|n| format!(" {n}"))
        .unwrap_or_default();
    let (verb, to) = if a.write {
        ("wrote", "to")
    } else {
        ("read", "from")
    };
    format!("{verb}{what} {to} {:08X}{name}", at.address)
}

fn value(r: &pb::Register, s: &Stop) -> Option<Register> {
    let raw = s.values.get(&r.id)?;
    let shown = registers::shown(r, Some(&s.values), s.before.as_ref());
    let mut value = shown.short;
    if r.kind == pb::RegisterKind::Float as i32
        && let Some(n) = float(&value_hex(raw, r.bits), r.bits)
    {
        let _ = write!(value, " ({n})");
    }
    Some(Register {
        name: r.name.clone(),
        value,
        changed: shown.changed,
    })
}

fn float(hex: &str, bits: u32) -> Option<String> {
    match bits {
        32 => u32::from_str_radix(hex, 16)
            .ok()
            .map(|b| f32::from_bits(b).to_string()),
        64 => u64::from_str_radix(hex, 16)
            .ok()
            .map(|b| f64::from_bits(b).to_string()),
        _ => None,
    }
    // A bit pattern that is no sensible number is not written out in 40 digits.
    .filter(|t| t.len() <= 12)
}

impl Stopped {
    /// The message about the stop: `asked`, else why it stopped there, with what the card shows and every register.
    pub fn message(&self, asked: Option<&str>) -> String {
        let s = self;
        let at = s
            .place
            .as_ref()
            .map(|p| format!(" ({p})"))
            .unwrap_or_default();
        let why = match s.title {
            "Breakpoint" => "at a breakpoint",
            "Watchpoint" => "at a watchpoint",
            "Exception" => "on an exception",
            "Step" => "after a step",
            "Run to Here" => "where I ran it to",
            _ => "because I paused it",
        };
        let ask = asked.unwrap_or(match s.title {
            "Exception" => "What went wrong, and where did the bad value come from?",
            "Watchpoint" => "What is this code doing with that address, and why?",
            _ => "What is the game doing here, and what brought it here?",
        });
        let mut out = format!(
            "{ask}\n\nThe game stopped {why}, on {} at {:08X}{at}.",
            s.cpu, s.pc
        );
        if !s.detail.is_empty() {
            let _ = write!(out, "\nDetails: {}", s.detail);
        }
        if !s.callers.is_empty() {
            let _ = write!(out, "\nCalled from: {}", s.callers.join(", "));
        }
        if !s.code.is_empty() {
            let _ = write!(
                out,
                "\n\n{:08X} runs next:\n```listing\n{}\n```",
                s.pc,
                s.code.trim_end()
            );
        }
        // Those the code names that are in another group (an FPU's) after the whole first one.
        let rest = s.registers.iter().filter(|r| !s.all.contains(r));
        let list: Vec<String> = s
            .all
            .iter()
            .chain(rest)
            .map(|r| format!("{} = {}", r.name, r.value))
            .collect();
        if !list.is_empty() {
            let rows: Vec<String> = list.chunks(4).map(|r| r.join("  ")).collect();
            let _ = write!(out, "\n\n```registers\n{}\n```", rows.join("\n"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pb::PauseReason as R;

    #[gpui_kit::test]
    fn shows_where_the_game_stopped(cx: &mut gpui_kit::TestAppContext) {
        let server = super::super::fake::Server::start();
        cx.update(register);
        server.attach(cx);
        cx.update(|cx| assert!(shown(cx).is_none(), "it runs"));

        server.stop_at(R::Breakpoint, 0x1000, 0x10);
        server.wait(cx, "the stop", |cx| shown(cx).is_some());
        cx.update(|cx| {
            let s = shown(cx).unwrap();
            assert_eq!(
                (s.title, s.cpu.as_str(), s.pc),
                ("Breakpoint", "cpu", 0x1000)
            );
            assert!(
                s.code
                    .lines()
                    .nth(s.line.unwrap())
                    .unwrap()
                    .contains("00001000")
            );
            // The code there names a0 only; nothing is known to have changed at the first stop.
            let names = |l: &[Register]| l.iter().map(|r| r.name.clone()).collect::<Vec<_>>();
            assert_eq!(names(&s.registers), ["a0"]);
            assert_eq!(names(&s.all), ["a0", "s0"]);
            assert!(!s.all.iter().any(|r| r.changed));
            let text = s.message(None);
            assert!(
                text.contains("stopped at a breakpoint, on cpu at 00001000."),
                "{text}"
            );
            assert!(
                text.contains("```registers\na0 = 00000010  s0 = 00000007\n```"),
                "{text}"
            );
            assert!(
                s.message(Some("Why here?"))
                    .starts_with("Why here?\n\nThe game")
            );
        });

        // A step goes on from it, and shows what it changed.
        server.stop_at(R::Step, 0x1004, 0x11);
        server.wait(cx, "the step", |cx| {
            shown(cx).is_some_and(|s| s.pc == 0x1004)
        });
        cx.update(|cx| {
            let s = shown(cx).unwrap();
            assert_eq!(s.title, "Step");
            let changed: Vec<_> = s.all.iter().map(|r| r.changed).collect();
            assert_eq!(changed, [true, false]);
        });

        // Closed, it stays so through steps and comes back with the next stop.
        cx.update(dismiss);
        server.stop_at(R::Step, 0x1008, 0x11);
        server.wait(cx, "the step", |cx| now(cx).is_some_and(|s| s.pc == 0x1008));
        cx.update(|cx| assert!(shown(cx).is_none()));
        server.go_on();
        server.wait(cx, "the game running", |cx| now(cx).is_none());
        server.stop_at(R::Watchpoint, 0x2000, 0x11);
        server.wait(cx, "the next stop", |cx| shown(cx).is_some());

        // A pause someone asked for shows no card, but can be asked about.
        server.go_on();
        server.wait(cx, "the game running", |cx| now(cx).is_none());
        server.stop_at(R::Requested, 0x3000, 0x11);
        server.wait(cx, "the pause", |cx| now(cx).is_some());
        cx.update(|cx| assert!(shown(cx).is_none()));
    }

    #[test]
    fn floats_are_told_when_they_are_numbers() {
        assert_eq!(float("3f800000", 32).as_deref(), Some("1"));
        assert_eq!(float("3fe0000000000000", 64).as_deref(), Some("0.5"));
        assert_eq!(float("00000001", 32), None);
    }
}
