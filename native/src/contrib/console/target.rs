//! The emulator Studio drives (`server/src/console/target.ts` and the web build's `consoleService.ts` in one,
//! as there is no server between them now): launching it with a port file (so it picks a free port and says
//! which) or attaching to one already running, following its events, and the state the Run and Debug views show.

use std::{
    collections::HashMap,
    future::Future,
    io::{BufRead, BufReader, Read},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{App, AsyncApp, Global};

use super::cdp::{self, Cdp, pb};
use crate::platform::output;

/// The Output channel the emulator's own output and its console events go to (the web build's `OUTPUT_CHANNEL`).
pub const OUTPUT_CHANNEL: &str = "Emulator";
const PORT_FILE_WAIT: Duration = Duration::from_secs(30);
const SAVE_CARDS_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum State {
    #[default]
    Idle,
    Launching,
    Connected,
    Exited,
    Error,
}

#[derive(Default)]
pub struct Console {
    pub state: State,
    /// The launch configuration's name, or "attached".
    pub name: String,
    pub address: Option<String>,
    /// Whether Studio started the emulator (and so stops it).
    pub launched: bool,
    pub error: Option<String>,
    pub hello: Option<pb::HelloReply>,
    pub description: Option<pb::TargetDescription>,
    /// The description the views see: the target's with the open memory dumps added (memory_dump.rs).
    merged: Option<pb::TargetDescription>,
    /// Where the target is paused (from Session events and calls); None while it runs.
    pub paused: Option<pb::PauseInfo>,
    /// Register values per CPU, read when the target pauses.
    pub registers: HashMap<String, HashMap<String, pb::Value>>,
    /// The values before the last read, to show which changed.
    pub registers_previous: HashMap<String, HashMap<String, pb::Value>>,
    pub breakpoints: Vec<pb::Breakpoint>,
    /// The loaded modules, in load order (with the "modules" capability).
    pub modules: Vec<pb::Module>,
    /// Counts pauses (and steps), so views refresh what they read on each.
    pub pauses: u64,
    cdp: Option<Cdp>,
    child: Option<Arc<Mutex<Child>>>,
    port_file: Option<PathBuf>,
    /// Bumped by each launch, attach or stop, so a stale launch's late steps are ignored.
    generation: u64,
}

impl Global for Console {}

pub fn console(cx: &App) -> Option<&Console> {
    cx.try_global::<Console>()
}

fn update<R>(cx: &mut App, f: impl FnOnce(&mut Console) -> R) -> R {
    let dumps = super::memory_dump::list(cx);
    let c = cx.default_global::<Console>();
    let r = f(c);
    c.merged = super::memory_dump::merge(c.description.as_ref(), &dumps);
    cx.refresh_windows();
    r
}

/// Makes the description again after the memory dumps change.
pub fn remerge(cx: &mut App) {
    update(cx, |_| ());
}

pub fn is_connected(cx: &App) -> bool {
    console(cx).is_some_and(|c| c.state == State::Connected && c.description.is_some())
}

/// The connected target's services, for streams (frames) that outlive one call.
pub fn connection(cx: &App) -> Option<Cdp> {
    console(cx).and_then(|c| c.cdp.clone())
}

/// Runs one frame and stops again (the game view's Advance one frame).
pub fn frame_advance(cx: &mut App) {
    call(
        cx,
        "Execution.FrameAdvance",
        |c| async move {
            c.execution_client()
                .frame_advance(pb::FrameAdvanceRequest { count: 1 })
                .await
        },
        |_, cx| refresh_status(cx),
    );
}

pub fn is_paused(cx: &App) -> bool {
    console(cx).is_some_and(|c| c.paused.is_some())
}

fn generation(cx: &App) -> u64 {
    console(cx).map(|c| c.generation).unwrap_or(0)
}

pub fn log(cx: &mut App, line: impl Into<String>) {
    output::append(cx, OUTPUT_CHANNEL, line.into());
}

// ── Calls ────────────────────────────────────────────────────────────────────

/// One unary call on the connected target; `then` gets the reply on the UI thread. Failures go to the Emulator
/// output channel.
pub fn call<T, Fut>(
    cx: &mut App,
    what: &'static str,
    request: impl FnOnce(Cdp) -> Fut,
    then: impl FnOnce(T, &mut App) + 'static,
) where
    T: Send + 'static,
    Fut: Future<Output = Result<tonic::Response<T>, tonic::Status>> + Send + 'static,
{
    let Some(cdp) = console(cx).and_then(|c| c.cdp.clone()) else {
        return;
    };
    let generation = generation(cx);
    let task = cdp::run(request(cdp));
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await;
        cx.update(|cx| {
            if super::target::generation(cx) != generation {
                return;
            }
            match result {
                Ok(Ok(reply)) => then(reply.into_inner(), cx),
                Ok(Err(status)) => log(cx, format!("[error] {what}: {}", cdp::describe(&status))),
                Err(e) => log(cx, format!("[error] {what}: {e}")),
            }
        });
    })
    .detach();
}

// ── Launch, attach, stop ─────────────────────────────────────────────────────

/// A launch configuration with its placeholders resolved: what to run.
#[derive(Clone, Debug, PartialEq)]
pub struct Launch {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
}

/// The port in an emulator's port file (`{"port": 28100}`), once it is complete.
pub fn read_port(text: &str) -> Option<u16> {
    let v: serde_json::Value = serde_json::from_str(text).ok()?;
    let port = v.get("port")?.as_u64()?;
    (1..65536).contains(&port).then_some(port as u16)
}

/// Starts an emulator and connects once it reports its port. One running now stops first, as Stop does.
pub fn launch(launch: Launch, cx: &mut App) {
    shutdown_then(cx, |cx| start(launch, cx));
}

fn start(launch: Launch, cx: &mut App) {
    let generation = update(cx, |c| {
        c.generation += 1;
        c.generation
    });
    let port_file =
        std::env::temp_dir().join(format!("cds-cdp-{}-{generation}.json", std::process::id()));
    let args: Vec<String> = launch
        .args
        .iter()
        .map(|a| a.replace("${portFile}", &port_file.display().to_string()))
        .collect();
    log(cx, format!("> {} {}", launch.program, args.join(" ")));

    let mut command = Command::new(&launch.program);
    command
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    if let Some(cwd) = launch.cwd.as_ref().filter(|c| !c.is_empty()) {
        command.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(e) => {
            update(cx, |c| {
                c.state = State::Error;
                c.name = launch.name.clone();
                c.error = Some(format!("{}: {e}", launch.program));
            });
            return;
        }
    };

    // The process's output, line by line, into the Emulator channel; and its exit.
    let (tx, mut rx) = mpsc::unbounded::<Result<String, Option<i32>>>();
    for pipe in [
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
    ]
    .into_iter()
    .flatten()
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                if tx.unbounded_send(Ok(line)).is_err() {
                    break;
                }
            }
        });
    }
    let child = Arc::new(Mutex::new(child));
    let waiter = child.clone();
    std::thread::spawn(move || {
        loop {
            let status = waiter.lock().map(|mut c| c.try_wait()).unwrap_or(Ok(None));
            match status {
                Ok(Some(status)) => {
                    let _ = tx.unbounded_send(Err(status.code()));
                    break;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(200)),
                Err(_) => break,
            }
        }
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(message) = rx.next().await {
            cx.update(|cx| match message {
                Ok(line) => log(cx, line),
                Err(code) => {
                    log(
                        cx,
                        format!(
                            "(exited with code {})",
                            code.map(|c| c.to_string()).unwrap_or_else(|| "?".into())
                        ),
                    );
                    if super::target::generation(cx) == generation {
                        update(cx, |c| {
                            c.state = State::Exited;
                            c.cdp = None;
                            c.child = None;
                            c.description = None;
                            c.paused = None;
                            c.error = code
                                .filter(|c| *c != 0)
                                .map(|c| format!("The emulator exited with code {c}."));
                        });
                    }
                }
            });
        }
    })
    .detach();

    let name = launch.name.clone();
    update(cx, |c| {
        c.state = State::Launching;
        c.name = name.clone();
        c.launched = true;
        c.error = None;
        c.child = Some(child);
        c.port_file = Some(port_file.clone());
    });

    // Wait for the port file, then connect.
    cx.spawn(async move |cx: &mut AsyncApp| {
        let deadline = std::time::Instant::now() + PORT_FILE_WAIT;
        while std::time::Instant::now() < deadline {
            cx.background_executor().timer(Duration::from_millis(200)).await;
            let still = cx.update(|cx| {
                super::target::generation(cx) == generation && console(cx).is_some_and(|c| c.state == State::Launching)
            });
            if !still {
                return;
            }
            if let Some(port) = std::fs::read_to_string(&port_file).ok().as_deref().and_then(read_port) {
                cx.update(|cx| connect(format!("127.0.0.1:{port}"), name, true, generation, cx));
                return;
            }
        }
        cx.update(|cx| {
            if super::target::generation(cx) == generation {
                update(cx, |c| {
                    c.state = State::Error;
                    c.error = Some("The emulator did not report a debug port within 30 seconds (does the configuration pass ${portFile}?).".into());
                });
            }
        });
    })
    .detach();
}

/// Connects to an emulator already running at `address` (host:port).
pub fn attach(address: String, cx: &mut App) {
    shutdown_then(cx, |cx| {
        let generation = update(cx, |c| {
            c.generation += 1;
            c.state = State::Launching;
            c.name = "attached".into();
            c.launched = false;
            c.error = None;
            c.generation
        });
        connect(address, "attached".into(), false, generation, cx);
    });
}

fn connect(address: String, name: String, launched: bool, generation: u64, cx: &mut App) {
    let task = cdp::run(Cdp::connect(address.clone()));
    cx.spawn(async move |cx: &mut AsyncApp| {
        let result = task.await;
        cx.update(|cx| {
            if super::target::generation(cx) != generation {
                return;
            }
            match result.and_then(|r| r) {
                Ok((cdp, hello)) => {
                    log(
                        cx,
                        format!(
                            "Connected to {} {} at {address}",
                            hello.emulator_name, hello.emulator_version
                        ),
                    );
                    update(cx, |c| {
                        c.state = State::Connected;
                        c.name = name;
                        c.address = Some(address);
                        c.launched = launched;
                        c.hello = Some(hello);
                        c.cdp = Some(cdp.clone());
                    });
                    follow_events(cdp, generation, cx);
                    super::open_game_on_connect(cx);
                    refresh_description(cx);
                    refresh_status(cx);
                    refresh_breakpoints(cx);
                }
                Err(error) => update(cx, |c| {
                    c.state = State::Error;
                    c.error = Some(error);
                }),
            }
        });
    })
    .detach();
}

/// Asks a launched emulator to save its memory cards, which ending its process would skip. None when there is none (an
/// attached one goes on running). Answers why they may not be saved.
fn save_cards(cx: &mut App) -> Option<impl Future<Output = Result<(), String>> + use<>> {
    let cdp = console(cx)
        .filter(|c| c.launched && c.child.is_some())
        .and_then(|c| c.cdp.clone())?;
    let flush = cdp::run(async move {
        cdp.storage_client()
            .flush(pb::FlushStorageRequest::default())
            .await
    });
    let timer = cx.background_executor().timer(SAVE_CARDS_WAIT);
    Some(async move {
        use futures::future::{Either, select};
        match select(Box::pin(flush), Box::pin(timer)).await {
            Either::Left((Ok(reply), _)) => cards_saved(reply.map(|_| ())),
            Either::Left((Err(e), _)) => Err(e),
            Either::Right(_) => Err("the emulator did not answer".into()),
        }
    })
}

/// An emulator with no storage to save says so, which is no failure.
fn cards_saved(reply: Result<(), tonic::Status>) -> Result<(), String> {
    match reply {
        Err(e) if e.code() != tonic::Code::Unimplemented => Err(cdp::describe(&e)),
        _ => Ok(()),
    }
}

fn log_cards(saved: Result<(), String>, cx: &mut App) {
    if let Err(e) = saved {
        log(
            cx,
            format!("[error] The memory cards may not be saved: {e}"),
        );
    }
}

/// Stops a launched emulator (once it saved its memory cards), or detaches from an attached one.
pub fn shutdown(cx: &mut App) {
    shutdown_then(cx, |_| {});
}

/// As `shutdown`; `then` runs when it stopped, unless something else stopped or started one meanwhile.
fn shutdown_then(cx: &mut App, then: impl FnOnce(&mut App) + 'static) {
    let Some(saving) = save_cards(cx) else {
        stop(cx);
        then(cx);
        return;
    };
    let generation = generation(cx);
    cx.spawn(async move |cx: &mut AsyncApp| {
        let saved = saving.await;
        cx.update(|cx| {
            log_cards(saved, cx);
            if super::target::generation(cx) == generation {
                stop(cx);
                then(cx);
            }
        });
    })
    .detach();
}

/// Before the window closes: the launched emulator saves its memory cards (it is stopped as the program quits).
pub fn before_close(cx: &mut App) -> Option<futures::future::LocalBoxFuture<'static, ()>> {
    let saving = save_cards(cx)?;
    let task = cx.spawn(async move |cx: &mut AsyncApp| {
        let saved = saving.await;
        cx.update(|cx| log_cards(saved, cx));
    });
    Some(Box::pin(task))
}

pub fn stop(cx: &mut App) {
    super::input_mix::reset(cx);
    let (child, port_file) = update(cx, |c| {
        c.generation += 1;
        c.cdp = None;
        c.state = State::Idle;
        c.description = None;
        c.paused = None;
        c.registers.clear();
        c.breakpoints.clear();
        c.modules.clear();
        c.hello = None;
        (c.child.take(), c.port_file.take())
    });
    if let Some(child) = child
        && let Ok(mut child) = child.lock()
    {
        let _ = child.kill();
    }
    if let Some(path) = port_file {
        let _ = std::fs::remove_file(path);
    }
}

// ── Events and state ─────────────────────────────────────────────────────────

fn follow_events(cdp: Cdp, generation: u64, cx: &mut App) {
    let (tx, mut rx) = mpsc::unbounded::<pb::Event>();
    cdp::spawn(async move {
        let Ok(reply) = cdp
            .session_client()
            .events(pb::EventsRequest { after: 0 })
            .await
        else {
            return;
        };
        let mut stream = reply.into_inner();
        while let Ok(Some(event)) = stream.message().await {
            if tx.unbounded_send(event).is_err() {
                break;
            }
        }
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(event) = rx.next().await {
            let alive = cx.update(|cx| {
                if super::target::generation(cx) != generation {
                    return false;
                }
                on_event(event, cx);
                true
            });
            if !alive {
                break;
            }
        }
    })
    .detach();
}

fn on_event(event: pb::Event, cx: &mut App) {
    use pb::event::Kind;
    match event.kind {
        Some(Kind::Paused(pause)) => {
            super::reveal_on_break(&pause, cx);
            update(cx, |c| {
                c.paused = Some(pause);
                c.pauses += 1;
            });
            refresh_registers(cx);
            refresh_breakpoints(cx);
            super::labels::refresh_symbols(cx);
        }
        Some(Kind::Module(_)) => {
            super::labels::refresh_symbols(cx);
            refresh_modules(cx);
        }
        Some(Kind::Resumed(_)) => update(cx, |c| c.paused = None),
        Some(Kind::DescriptionChanged(_)) => refresh_description(cx),
        Some(Kind::Console(out)) => {
            let source = if out.source.is_empty() {
                String::new()
            } else {
                format!("[{}] ", out.source)
            };
            for line in out.text.lines() {
                log(cx, format!("{source}{line}"));
            }
        }
        Some(Kind::BreakpointLogged(logged)) => log(
            cx,
            format!(
                "[breakpoint {}] {} at {:08x}: {}",
                logged.breakpoint_id, logged.cpu, logged.pc, logged.message
            ),
        ),
        _ => {}
    }
}

pub fn refresh_description(cx: &mut App) {
    call(
        cx,
        "Target.Describe",
        |c| async move { c.target_client().describe(pb::DescribeRequest {}).await },
        |d, cx| {
            // The packs' register maps fill in the I/O registers the emulator does not list.
            let d = super::hardware_map::apply(d, cx);
            update(cx, |c| c.description = Some(d));
            refresh_registers(cx);
            refresh_modules(cx);
            super::label_sets::follow_game(cx);
            super::labels::refresh_symbols(cx);
        },
    );
}

/// Whether the target says it can do `capability` ("modules", "symbols"…).
pub fn has_capability(cx: &App, capability: &str) -> bool {
    description(cx).is_some_and(|d| d.capabilities.iter().any(|c| c == capability))
}

/// Reads the module list again (several modules loading together ask once each; each answer replaces the list).
pub fn refresh_modules(cx: &mut App) {
    if !has_capability(cx, "modules") {
        if console(cx).is_some_and(|c| !c.modules.is_empty()) {
            update(cx, |c| c.modules.clear());
        }
        return;
    }
    call(
        cx,
        "Modules.List",
        |c| async move {
            c.modules_client()
                .list(pb::ListModulesRequest::default())
                .await
        },
        |reply, cx| update(cx, |c| c.modules = reply.modules),
    );
}

pub fn refresh_status(cx: &mut App) {
    call(
        cx,
        "Session.Status",
        |c| async move { c.session_client().status(pb::StatusRequest {}).await },
        |s, cx| {
            let paused =
                (s.state == pb::RunState::Paused as i32).then(|| s.pause.unwrap_or_default());
            update(cx, |c| {
                c.pauses += 1;
                c.paused = paused;
            });
            refresh_registers(cx);
        },
    );
}

/// Reads every CPU's registers (they are shown while paused; a running target's change every instant).
pub fn refresh_registers(cx: &mut App) {
    let cpus: Vec<String> = console(cx)
        .and_then(|c| c.description.as_ref())
        .map(|d| d.cpus.iter().map(|c| c.id.clone()).collect())
        .unwrap_or_default();
    for cpu in cpus {
        refresh_cpu_registers(cpu, cx);
    }
}

/// Reads one CPU's registers (while running too: a snapshot), keeping the last values to show what changed.
pub fn refresh_cpu_registers(cpu: String, cx: &mut App) {
    let id = cpu.clone();
    call(
        cx,
        "Registers.Read",
        move |c| async move {
            c.registers_client()
                .read(pb::ReadRegistersRequest {
                    cpu,
                    groups: vec![],
                })
                .await
        },
        move |r, cx| {
            update(cx, |c| {
                if let Some(old) = c.registers.insert(id.clone(), r.values) {
                    c.registers_previous.insert(id, old);
                }
            })
        },
    );
}

/// Writes a register (Set PC, an edited value), then reads the CPU's registers again.
pub fn write_register(cpu: String, register: String, bytes: Vec<u8>, cx: &mut App) {
    let id = cpu.clone();
    call(
        cx,
        "Registers.Write",
        move |c| async move {
            c.registers_client()
                .write(pb::WriteRegisterRequest {
                    cpu,
                    register,
                    value: Some(pb::Value { bytes, u64: None }),
                })
                .await
        },
        move |_, cx| {
            refresh_cpu_registers(id, cx);
            // A moved PC shows in the pause's program counters, which Session.Status reads again.
            refresh_status(cx);
        },
    );
}

pub fn refresh_breakpoints(cx: &mut App) {
    call(
        cx,
        "Breakpoints.List",
        |c| async move {
            c.breakpoints_client()
                .list(pb::ListBreakpointsRequest {})
                .await
        },
        |r, cx| update(cx, |c| c.breakpoints = r.breakpoints),
    );
}

// ── Execution ────────────────────────────────────────────────────────────────

/// The CPU stepping applies to: the one that stopped, else the first.
pub fn step_cpu(cx: &App) -> Option<String> {
    let c = console(cx)?;
    c.paused
        .as_ref()
        .map(|p| p.cpu.clone())
        .filter(|id| !id.is_empty())
        .or_else(|| c.description.as_ref()?.cpus.first().map(|c| c.id.clone()))
}

pub fn pause(cx: &mut App) {
    call(
        cx,
        "Execution.Pause",
        |c| async move { c.execution_client().pause(pb::PauseRequest {}).await },
        |r, cx| {
            update(cx, |c| {
                c.paused = Some(r.pause.unwrap_or_default());
                c.pauses += 1;
            });
            refresh_registers(cx);
        },
    );
}

/// Marks the target running after a Resume or Run To replied, unless it paused again meanwhile: a breakpoint
/// right after can stop it before the reply arrives, and its Paused event must win.
fn running_unless_paused_since(pauses: u64, cx: &mut App) {
    update(cx, |c| {
        if c.pauses == pauses {
            c.paused = None;
        }
    });
}

fn pause_count(cx: &App) -> u64 {
    console(cx).map(|c| c.pauses).unwrap_or(0)
}

pub fn resume(cx: &mut App) {
    let pauses = pause_count(cx);
    call(
        cx,
        "Execution.Resume",
        |c| async move { c.execution_client().resume(pb::ResumeRequest {}).await },
        move |_, cx| running_unless_paused_since(pauses, cx),
    );
}

pub fn step(kind: pb::StepKind, cx: &mut App) {
    let Some(cpu) = step_cpu(cx) else { return };
    call(
        cx,
        "Execution.Step",
        move |c| async move {
            c.execution_client()
                .step(pb::StepRequest {
                    cpu,
                    kind: kind as i32,
                    count: 1,
                })
                .await
        },
        |r, cx| {
            update(cx, |c| {
                c.paused = Some(r.pause.unwrap_or_default());
                c.pauses += 1;
            });
            refresh_registers(cx);
        },
    );
}

pub fn reset(cx: &mut App) {
    call(
        cx,
        "Execution.Reset",
        |c| async move {
            c.execution_client()
                .reset(pb::ResetRequest { hard: false })
                .await
        },
        |_, _| {},
    );
}

pub fn set_breakpoint_enabled(id: u64, enabled: bool, cx: &mut App) {
    call(
        cx,
        "Breakpoints.SetEnabled",
        move |c| async move {
            c.breakpoints_client()
                .set_enabled(pb::SetBreakpointEnabledRequest { id, enabled })
                .await
        },
        |_, cx| refresh_breakpoints(cx),
    );
}

pub fn remove_breakpoint(id: u64, cx: &mut App) {
    call(
        cx,
        "Breakpoints.Remove",
        move |c| async move {
            c.breakpoints_client()
                .remove(pb::RemoveBreakpointRequest { id })
                .await
        },
        |_, cx| refresh_breakpoints(cx),
    );
}

/// Adds an execute breakpoint at `address` on `cpu` (in its code space).
pub fn add_breakpoint(cpu: String, address: u64, cx: &mut App) {
    let space = console(cx)
        .and_then(|c| c.description.as_ref())
        .and_then(|d| d.cpus.iter().find(|c| c.id == cpu))
        .map(|c| c.code_space.clone())
        .unwrap_or_default();
    let breakpoint = pb::Breakpoint {
        kind: pb::BreakpointKind::Execute as i32,
        cpu,
        address: Some(pb::Address { space, address }),
        length: 4,
        action: pb::BreakpointAction::Pause as i32,
        enabled: true,
        ..Default::default()
    };
    call(
        cx,
        "Breakpoints.Set",
        move |c| async move {
            c.breakpoints_client()
                .set(pb::SetBreakpointRequest {
                    breakpoint: Some(breakpoint),
                })
                .await
        },
        |_, cx| refresh_breakpoints(cx),
    );
}

/// Pauses when `cpu` reads, writes or does either (`kind`) to `length` bytes at `address` in `space`.
pub fn add_watchpoint(
    cpu: String,
    space: String,
    address: u64,
    length: u64,
    kind: pb::BreakpointKind,
    cx: &mut App,
) {
    let breakpoint = pb::Breakpoint {
        kind: kind as i32,
        cpu,
        address: Some(pb::Address { space, address }),
        length,
        action: pb::BreakpointAction::Pause as i32,
        enabled: true,
        ..Default::default()
    };
    call(
        cx,
        "Breakpoints.Set",
        move |c| async move {
            c.breakpoints_client()
                .set(pb::SetBreakpointRequest {
                    breakpoint: Some(breakpoint),
                })
                .await
        },
        |_, cx| refresh_breakpoints(cx),
    );
}

/// Runs until `cpu` reaches `address` (Run to Cursor).
pub fn run_to(cpu: String, address: u64, cx: &mut App) {
    let pauses = pause_count(cx);
    call(
        cx,
        "Execution.RunTo",
        move |c| async move {
            c.execution_client()
                .run_to(pb::RunToRequest { cpu, address })
                .await
        },
        move |_, cx| running_unless_paused_since(pauses, cx),
    );
}

/// The breakpoint on `cpu` at `address`, if any.
pub fn breakpoint_at(cx: &App, cpu: &str, address: u64) -> Option<pb::Breakpoint> {
    console(cx)?
        .breakpoints
        .iter()
        .find(|b| {
            b.cpu == cpu
                && b.kind == pb::BreakpointKind::Execute as i32
                && b.address.as_ref().is_some_and(|a| a.address == address)
        })
        .cloned()
}

/// Toggle Breakpoint (F9): removes the one at `address`, else adds one.
pub fn toggle_breakpoint(cpu: String, address: u64, cx: &mut App) {
    match breakpoint_at(cx, &cpu, address) {
        Some(b) => remove_breakpoint(b.id, cx),
        None => add_breakpoint(cpu, address, cx),
    }
}

/// The target's description with the open memory dumps' CPUs and spaces (only those while none is connected).
pub fn description(cx: &App) -> Option<&pb::TargetDescription> {
    console(cx)?.merged.as_ref()
}

#[cfg(test)]
mod tests {
    use super::read_port;

    #[test]
    fn reads_the_port_file() {
        assert_eq!(read_port(r#"{"port": 28100}"#), Some(28100));
        assert_eq!(read_port(r#"{"port": 0}"#), None);
        assert_eq!(read_port(r#"{"po"#), None, "a file still being written");
    }
}
