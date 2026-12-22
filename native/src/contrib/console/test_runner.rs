//! Code Test Run: runs a piece of assembly on the paused game and checks what it leaves. The code is compiled with
//! the emulator's compiler and written to free memory; the registers and words the test sets are set, the EE runs
//! from the code's first instruction to its end (Run To), and the expectations are checked against the registers
//! and memory it left. Then everything is put back: the memory the test wrote, and the registers, so the game goes
//! on as before (paused, or running again if it was).

use std::time::Duration;

use gpui_kit::{
    App, AppContext, AsyncApp, Context, Entity, FocusHandle, Focusable, Global, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    component::{
        Sizable,
        input::{Input, InputState, Textarea, TextareaState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};

use super::{
    cdp::{self, Cdp, pb},
    cheats,
    hook_wizard::{STACK_AREA, free_space, heading, note, size_text, tool},
    hooks::{self, FreeRun},
    target,
    test_run::{self, Check, Outcome, Place, Setting},
};
use crate::{
    base::{icons, storage},
    platform::contributions::EditorInput,
    theme, workbench,
};

pub const TEST_RUNNER: &str = "console.testRun";
const STORED_AT: &str = "testRun.at";
const STORED_BODY: &str = "testRun.body";
const STORED_BEFORE: &str = "testRun.before";
const STORED_EXPECT: &str = "testRun.expect";
/// How long the code may run before the test gives up on reaching its end.
const LIMIT: Duration = Duration::from_secs(2);
const ERROR: u32 = 0xf48771;
const GOOD: u32 = 0x89d185;

/// Set while a test runs, so its stop does not bring Disassembly forward.
#[derive(Default)]
pub struct Running(pub bool);

impl Global for Running {}

pub fn show(window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(
        EditorInput {
            type_id: TEST_RUNNER,
            resource: "console-test-run".into(),
            title: "Code Test Run".into(),
            icon: icons::BEAKER,
            description: None,
        },
        true,
        window,
        cx,
    );
}

/// What a run found.
#[derive(Clone, Debug)]
pub struct Report {
    outcomes: Vec<Outcome>,
    changed: Vec<(String, u32, u32)>,
    /// Whether the code reached its end; else where it was stopped.
    finished: bool,
    stopped_at: u32,
    resumed: bool,
}

pub struct TestRunner {
    focus: FocusHandle,
    at: Entity<InputState>,
    body: Entity<TextareaState>,
    before: Entity<TextareaState>,
    expect: Entity<TextareaState>,
    runs: Vec<FreeRun>,
    searching: bool,
    running: bool,
    report: Option<Result<Report, String>>,
}

fn textarea(
    key: &'static str,
    placeholder: &'static str,
    rows: (usize, usize),
    window: &mut Window,
    cx: &mut Context<TestRunner>,
) -> Entity<TextareaState> {
    let state = cx.new(|cx| {
        let mut s = TextareaState::new(window, cx)
            .auto_grow(rows.0, rows.1)
            .placeholder(placeholder);
        s.set_value(storage::get_string(key).unwrap_or_default(), window, cx);
        s
    });
    cx.subscribe(
        &state,
        move |_, s, e: &gpui_kit::component::input::InputEvent, cx| {
            if matches!(e, gpui_kit::component::input::InputEvent::Change) {
                storage::set_soon(cx, key, s.read(cx).value().to_string());
            }
        },
    )
    .detach();
    state
}

impl TestRunner {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let at = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("000F0000");
            s.set_value(
                storage::get_string(STORED_AT).unwrap_or_default(),
                window,
                cx,
            );
            s
        });
        cx.subscribe(
            &at,
            |_, s, e: &gpui_kit::component::input::InputEvent, cx| {
                if matches!(e, gpui_kit::component::input::InputEvent::Change) {
                    storage::set_soon(cx, STORED_AT, s.read(cx).value().to_string());
                }
            },
        )
        .detach();
        Self {
            focus: cx.focus_handle(),
            at,
            body: textarea(
                STORED_BODY,
                "  // The code to test, for example:\n  addu v0, a0, a1\n  sll v0, v0, 1",
                (8, 24),
                window,
                cx,
            ),
            before: textarea(
                STORED_BEFORE,
                "a0 = 5\na1 = $10\n[000A0000] = 0",
                (3, 12),
                window,
                cx,
            ),
            expect: textarea(
                STORED_EXPECT,
                "v0 == 42\n[000A0000] != 0",
                (3, 12),
                window,
                cx,
            ),
            runs: Vec::new(),
            searching: false,
            running: false,
            report: None,
        }
    }

    fn address(&self, cx: &App) -> Option<u32> {
        hooks::parse_address(&self.at.read(cx).value()).filter(|a| a.is_multiple_of(4))
    }

    fn find_free_space(&mut self, cx: &mut Context<Self>) {
        self.searching = true;
        self.runs.clear();
        cx.notify();
        let weak = cx.entity().downgrade();
        free_space(cx, move |runs, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.searching = false;
                match runs {
                    Ok(runs) => this.runs = runs,
                    Err(e) => this.report = Some(Err(e)),
                }
                cx.notify();
            });
        });
    }

    fn fail(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.running = false;
        self.report = Some(Err(text.into()));
        cx.notify();
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if self.running {
            return;
        }
        let Some(at) = self.address(cx) else {
            return self.fail(
                "Choose where the code runs: an address of free memory, a multiple of 4.",
                cx,
            );
        };
        let setup = match test_run::parse_setup(&self.before.read(cx).value()) {
            Ok(s) => s,
            Err(e) => return self.fail(e, cx),
        };
        let checks = match test_run::parse_checks(&self.expect.read(cx).value()) {
            Ok(c) => c,
            Err(e) => return self.fail(e, cx),
        };
        let body = self.body.read(cx).value().to_string();
        self.running = true;
        self.report = None;
        cx.notify();
        let weak = cx.entity().downgrade();
        test(cx, at, body, setup, checks, move |report, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.running = false;
                this.report = Some(report);
                cx.notify();
            });
        });
    }
}

/// Runs `body` at `at` on the game with the registers and memory of `setup`, judges `checks`, and puts everything
/// back (the Code Test Run's run, which Claude's tool_test_run makes too).
pub fn test(
    cx: &mut App,
    at: u32,
    body: String,
    setup: Vec<Setting>,
    checks: Vec<Check>,
    done: impl FnOnce(Result<Report, String>, &mut App) + 'static,
) {
    let Some(conn) = target::connection(cx) else {
        return done(Err("Start the game: the code runs on it.".into()), cx);
    };
    if body.trim().is_empty() {
        return done(Err("Write the code to test.".into()), cx);
    }
    if cx.try_global::<Running>().is_some_and(|r| r.0) {
        return done(Err("A test is running already.".into()), cx);
    }
    cheats::compile(cx, test_run::script(at, &body), move |result, cx| {
        if let Some(d) = result.first_error() {
            let text = format!("Line {}: {}", d.line.saturating_sub(1).max(1), d.message);
            return done(Err(text), cx);
        }
        let pairs: Vec<(u32, u32)> = result
            .codes
            .iter()
            .map(|(c, _)| (c.code, c.value))
            .collect();
        let other = pairs.iter().filter(|(c, _)| c >> 28 != 2).count();
        let Some(end) = test_run::end_of(&pairs).filter(|_| other == 0) else {
            return done(
                Err("Only instructions can be tested: the script made codes that are not plain writes.".into()),
                cx,
            );
        };
        let (writes, _) = cheats::once_writes(&result.code_list(), 0x01ff_ffff);
        cx.set_global(Running(true));
        let task = cdp::run(run_test(conn, at, end, writes, setup, checks));
        cx.spawn(async move |cx: &mut AsyncApp| {
            let report = match task.await {
                Ok(r) => r,
                Err(e) => Err(e),
            };
            cx.update(|cx| {
                cx.set_global(Running(false));
                target::refresh_status(cx);
                target::refresh_registers(cx);
                done(report, cx);
            });
        })
        .detach();
    });
}

/// A report as text: each check, what changed, whether it ended.
pub fn report_text(r: &Report) -> String {
    let passed = r.outcomes.iter().filter(|o| o.passed).count();
    let mut out = format!("{passed} of {} checks passed.\n", r.outcomes.len());
    for o in &r.outcomes {
        out.push_str(&format!(
            "{} {} (found {:08X})\n",
            if o.passed { "PASS" } else { "FAIL" },
            o.check.text,
            o.found
        ));
    }
    if r.finished {
        out.push_str("The code reached its end.\n");
    } else {
        out.push_str(&format!(
            "The code did not reach its end in time: stopped at {:08X}.\n",
            r.stopped_at
        ));
    }
    if !r.changed.is_empty() {
        out.push_str("Registers it changed:\n");
        for (name, before, after) in &r.changed {
            out.push_str(&format!("  {name}: {before:08X} -> {after:08X}\n"));
        }
    }
    out.push_str("Memory and registers were put back");
    out.push_str(if r.resumed {
        "; the game runs on."
    } else {
        "."
    });
    out
}

fn status(s: tonic::Status) -> String {
    cdp::describe(&s)
}

fn word(bytes: &[u8]) -> u32 {
    let mut b = [0; 4];
    let n = bytes.len().min(4);
    b[..n].copy_from_slice(&bytes[..n]);
    u32::from_le_bytes(b)
}

fn low_word(v: &pb::Value) -> u32 {
    if v.bytes.is_empty() {
        v.u64.unwrap_or(0) as u32
    } else {
        word(&v.bytes)
    }
}

/// The run itself, on the CDP runtime: pause, keep, write, run, read, put back.
async fn run_test(
    conn: Cdp,
    at: u32,
    end: u32,
    writes: Vec<(u64, Vec<u8>)>,
    setup: Vec<Setting>,
    checks: Vec<Check>,
) -> Result<Report, String> {
    const SPACE: &str = "ee";
    let mut session = conn.session_client();
    let mut execution = conn.execution_client();
    let mut registers = conn.registers_client();
    let mut memory = conn.memory_client();
    let state = session
        .status(pb::StatusRequest {})
        .await
        .map_err(status)?
        .into_inner()
        .state;
    let was_running = state == pb::RunState::Running as i32;
    if state == pb::RunState::NoGame as i32 {
        return Err("No game is running.".into());
    }
    if was_running {
        execution.pause(pb::PauseRequest {}).await.map_err(status)?;
    }
    let read = |values: &std::collections::HashMap<String, pb::Value>| -> Vec<(String, u32)> {
        test_run::GPRS
            .iter()
            .filter_map(|r| values.get(*r).map(|v| ((*r).to_owned(), low_word(v))))
            .collect()
    };
    let saved = registers
        .read(pb::ReadRegistersRequest {
            cpu: "ee".into(),
            groups: vec![],
        })
        .await
        .map_err(status)?
        .into_inner()
        .values;

    // The memory the test writes, kept to put back: the code, and the words it sets.
    let mut ranges: Vec<(u32, u32)> = vec![(at, end + 4 - at)];
    for s in &setup {
        if let Place::Word(a) = s.place {
            ranges.push((a, 4));
        }
    }
    let mut kept = Vec::new();
    for (address, length) in ranges {
        let data = memory
            .read(pb::ReadMemoryRequest {
                range: Some(pb::AddressRange {
                    space: SPACE.into(),
                    address: u64::from(address),
                    length: u64::from(length),
                }),
                peek: true,
            })
            .await
            .map_err(status)?
            .into_inner()
            .data;
        kept.push((address, data));
    }

    let outcome = async {
        let write = |address: u64, data: Vec<u8>| pb::WriteMemoryRequest {
            address: Some(pb::Address {
                space: SPACE.into(),
                address,
            }),
            data,
        };
        for (address, data) in &writes {
            memory.write(write(*address, data.clone())).await?;
        }
        let set = |register: &str, value: u64| pb::WriteRegisterRequest {
            cpu: "ee".into(),
            register: register.into(),
            value: Some(pb::Value {
                bytes: Vec::new(),
                u64: Some(value),
            }),
        };
        for s in &setup {
            match &s.place {
                Place::Word(a) => {
                    memory
                        .write(write(u64::from(*a), s.value.to_le_bytes().to_vec()))
                        .await?;
                }
                Place::Register(r) => {
                    registers
                        .write(set(r, test_run::register_value(s.value)))
                        .await?;
                }
            }
        }
        // Code that ends `jr ra` returns to the stop too.
        if !setup
            .iter()
            .any(|s| s.place == Place::Register("ra".into()))
        {
            registers
                .write(set("ra", test_run::register_value(end)))
                .await?;
        }
        let before = {
            let values = registers
                .read(pb::ReadRegistersRequest {
                    cpu: "ee".into(),
                    groups: vec![],
                })
                .await?
                .into_inner()
                .values;
            read(&values)
        };
        registers.write(set("pc", u64::from(at))).await?;
        execution
            .run_to(pb::RunToRequest {
                cpu: "ee".into(),
                address: u64::from(end),
            })
            .await?;
        let started = std::time::Instant::now();
        let mut paused = false;
        while started.elapsed() < LIMIT {
            let s = session.status(pb::StatusRequest {}).await?.into_inner();
            if s.state == pb::RunState::Paused as i32 {
                paused = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        if !paused {
            execution.pause(pb::PauseRequest {}).await?;
        }
        let values = registers
            .read(pb::ReadRegistersRequest {
                cpu: "ee".into(),
                groups: vec![],
            })
            .await?
            .into_inner()
            .values;
        let stopped_at = values.get("pc").map(low_word).unwrap_or(0);
        let after = read(&values);
        let mut outcomes = Vec::new();
        for c in &checks {
            let found = match &c.place {
                Place::Register(r) => after.iter().find(|(n, _)| n == r).map(|x| x.1).unwrap_or(0),
                Place::Word(a) => word(
                    &memory
                        .read(pb::ReadMemoryRequest {
                            range: Some(pb::AddressRange {
                                space: SPACE.into(),
                                address: u64::from(*a),
                                length: 4,
                            }),
                            peek: true,
                        })
                        .await?
                        .into_inner()
                        .data,
                ),
            };
            outcomes.push(test_run::judge(c, found));
        }
        Ok::<_, tonic::Status>(Report {
            outcomes,
            changed: test_run::changed(&before, &after),
            finished: stopped_at & 0x01ff_ffff == end,
            stopped_at,
            resumed: was_running,
        })
    }
    .await;

    // Put everything back, whatever happened.
    for (address, data) in kept.into_iter().rev() {
        let _ = memory
            .write(pb::WriteMemoryRequest {
                address: Some(pb::Address {
                    space: SPACE.into(),
                    address: u64::from(address),
                }),
                data,
            })
            .await;
    }
    for id in test_run::GPRS.iter().copied().chain(["hi", "lo", "pc"]) {
        if let Some(v) = saved.get(id) {
            let _ = registers
                .write(pb::WriteRegisterRequest {
                    cpu: "ee".into(),
                    register: id.into(),
                    value: Some(v.clone()),
                })
                .await;
        }
    }
    if was_running {
        let _ = execution.resume(pb::ResumeRequest {}).await;
    }
    outcome.map_err(status)
}

impl Focusable for TestRunner {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn boxed(textarea: &Entity<TextareaState>) -> gpui_kit::Div {
    div()
        .rounded(px(2.))
        .border_1()
        .border_color(theme::input_border())
        .bg(theme::input_bg())
        .font_family("Consolas")
        .child(Textarea::new(textarea).appearance(false))
}

fn mono(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .font_family("Consolas")
        .text_size(px(12.))
        .child(text.into())
}

impl TestRunner {
    fn render_report(&self) -> Option<gpui_kit::AnyElement> {
        let report = match self.report.as_ref()? {
            Ok(r) => r,
            Err(e) => return Some(note(e.clone(), Some(ERROR)).into_any_element()),
        };
        let passed = report.outcomes.iter().filter(|o| o.passed).count();
        let all = report.finished && passed == report.outcomes.len();
        let mut out = div().flex().flex_col().gap(px(6.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(rgb(if all { GOOD } else { ERROR }))
                .child(crate::base::icons::icon(if all { icons::PASS } else { icons::ERROR }, px(14.)))
                .child(if !report.finished {
                    format!(
                        "The code did not reach its end: it was stopped at {:08X} after {} seconds, or a breakpoint stopped it.",
                        report.stopped_at,
                        LIMIT.as_secs()
                    )
                } else if report.outcomes.is_empty() {
                    "The code ran to its end.".into()
                } else {
                    format!("{passed} of {} expectations hold.", report.outcomes.len())
                }),
        );
        for o in &report.outcomes {
            out = out.child(
                div()
                    .flex()
                    .gap(px(10.))
                    .text_color(rgb(if o.passed { GOOD } else { ERROR }))
                    .child(mono(if o.passed { "pass" } else { "FAIL" }).w(px(32.)))
                    .child(mono(o.check.text.clone()).w(px(200.)))
                    .child(mono(format!("found {:08X} ({})", o.found, o.found as i32))),
            );
        }
        if !report.changed.is_empty() {
            out = out.child(heading("Registers the code changed"));
            for (r, b, a) in &report.changed {
                out = out.child(mono(format!("{r:<3} {b:08X} -> {a:08X} ({})", *a as i32)));
            }
        }
        out = out.child(note(
            if report.resumed {
                "The memory and registers are back as they were, and the game runs on."
            } else {
                "The memory and registers are back as they were; the game is still paused."
            },
            None,
        ));
        Some(out.into_any_element())
    }
}

impl Render for TestRunner {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = target::is_connected(cx);
        let can_run = connected && !self.running && self.address(cx).is_some();
        let chosen = self.address(cx);
        let mut runs = div().flex().flex_wrap().gap(px(6.));
        for (i, run) in self.runs.iter().copied().enumerate().take(8) {
            runs = runs.child(
                div()
                    .id(("test-run-space", i))
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::list_hover()))
                    .when(chosen == Some(run.address), |d| {
                        d.bg(theme::list_inactive_selection())
                    })
                    .child(mono(format!(
                        "{:08X} {}{}",
                        run.address,
                        size_text(run.length),
                        if run.address >= STACK_AREA {
                            ", near the stack"
                        } else {
                            ""
                        }
                    )))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.at.update(cx, |s, cx| {
                            s.set_value(format!("{:08X}", run.address), window, cx)
                        });
                        cx.notify();
                    })),
            );
        }
        div()
            .id("test-runner")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .p(px(18.))
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground())
            .child(
                div()
                    .max_w(px(760.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(12.))
                            .child(
                                div()
                                    .text_size(px(20.))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child("Code Test Run"),
                            )
                            .child(div().text_color(theme::description_foreground()).child(
                                "Runs your assembly on the game once and checks what it leaves; then puts everything back.",
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(heading("1. The code"))
                            .child(boxed(&self.body))
                            .child(note(
                                "Code Designer Script. The run stops after the last instruction, or when the code returns with jr ra.",
                                None,
                            )),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(heading("2. Run it at"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(div().w(px(120.)).child(Input::new(&self.at).small()))
                                    .child(
                                        tool("test-find", icons::SEARCH, "Find Free Space", connected && !self.searching)
                                            .tooltip(|w, cx| Tooltip::new("Look for runs of zeros in EE RAM").build(w, cx))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if connected && !this.searching {
                                                    this.find_free_space(cx)
                                                }
                                            })),
                                    ),
                            )
                            .when(self.searching, |d| d.child(note("Reading EE RAM…", None)))
                            .child(runs),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(14.))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(heading("3. Before"))
                                    .child(boxed(&self.before))
                                    .child(note("Registers and words to set: a0 = 5, [000A0000] = $10", None)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(heading("4. Expect"))
                                    .child(boxed(&self.expect))
                                    .child(note("What should hold after: v0 == 42, [000A0000] != 0", None)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                tool(
                                    "test-run",
                                    icons::PLAY,
                                    if self.running { "Running…" } else { "Run Test" },
                                    can_run,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if can_run {
                                        this.run(cx)
                                    }
                                })),
                            )
                            .when(!connected, |d| d.child(note("Start the game to run a test.", None))),
                    )
                    .children(self.render_report()),
            )
    }
}
