//! The Hook Wizard: makes the game run your assembly. Choose an instruction to hook (Hook Here in Disassembly),
//! free memory for your code (Find Free Space looks for zeros in EE RAM; Watch It traces the place while the game
//! plays to see that nothing uses it), write your code, and the wizard writes the rest (hooks.rs): the jump, the
//! registers saved and restored, the instructions the jump replaced, and the way back. The script compiles with the
//! emulator's own compiler as you type; add it to the cheat list, or apply it to the running game now.

use std::{cell::Cell, rc::Rc, time::Duration};

use futures::StreamExt;
use gpui_kit::{
    AnyElement, App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};

use super::{
    cdp::{self, pb},
    cheats::{self, CdsResult},
    hooks::{self, FreeRun, Kind, Options, Site},
    target,
};
use crate::{
    base::{
        icons::{self, Glyph, icon},
        storage,
    },
    platform::{contributions::EditorInput, output},
    theme, workbench,
};

pub const HOOK_WIZARD: &str = "console.hookWizard";
const STORED_BODY: &str = "hookWizard.body";
const STORED_CAVE: &str = "hookWizard.cave";
const STORED_SAVE: &str = "hookWizard.save";
const STORED_FIRST: &str = "hookWizard.movedFirst";
/// The cheat engine's name for what Apply Now sends.
const ENGINE_NAME: &str = "Hook Wizard";
/// EE RAM searched for free space: past the kernel, to the end of the 32 MiB.
const SEARCH_FROM: u32 = 0x0008_0000;
const SEARCH_TO: u32 = 0x0200_0000;
const CHUNK: u32 = 8 << 20;
/// The top of EE RAM, where games keep their stack: zeros here are often only stack not used yet.
pub(super) const STACK_AREA: u32 = 0x01e0_0000;
/// Runs smaller than this are not offered.
const MIN_RUN: u32 = 0x400;
/// How long Watch It traces the cave.
const WATCH: Duration = Duration::from_secs(10);
/// The quiet time after typing before the script compiles.
const SETTLE: Duration = Duration::from_millis(400);

const ERROR: u32 = 0xf48771;
const GOOD: u32 = 0x89d185;
const WARN: u32 = 0xcca700;

/// An address from Hook Here, with a serial so the same address twice is still news.
#[derive(Default)]
struct Request(Option<(u32, u64)>);

impl Global for Request {}

/// Opens the wizard, on `address` when given (Disassembly's Hook Here).
pub fn show(address: Option<u32>, window: &mut Window, cx: &mut App) {
    if let Some(address) = address {
        let r = cx.default_global::<Request>();
        let serial = r.0.map(|x| x.1 + 1).unwrap_or(1);
        r.0 = Some((address, serial));
    }
    workbench::editors::open_editor(
        EditorInput {
            type_id: HOOK_WIZARD,
            resource: "console-hook-wizard".into(),
            title: "Hook Wizard".into(),
            icon: icons::DEBUG_STEP_INTO,
            description: None,
        },
        true,
        window,
        cx,
    );
    cx.refresh_windows();
}

/// What Watch It found.
#[derive(Clone, Debug, PartialEq)]
enum Watch {
    Watching,
    Quiet,
    Used { count: u64, pc: u64, write: bool },
    Failed(String),
}

pub struct HookWizard {
    focus: FocusHandle,
    at: Entity<InputState>,
    cave: Entity<InputState>,
    body: Entity<TextareaState>,
    options: Options,
    seen_request: u64,
    /// The instructions at the hook address, or why they could not be read.
    site: Option<Result<Site, String>>,
    site_loads: u64,
    runs: Vec<FreeRun>,
    searching: bool,
    search_error: Option<String>,
    watch: Option<Watch>,
    /// The script last compiled, and what it gave.
    compiled: Option<(String, CdsResult)>,
    compiling: bool,
    edits: u64,
    status: Option<(String, bool)>,
    /// The tab's width when last drawn: narrow tabs put the script under the form.
    width: Rc<Cell<f32>>,
    _subscriptions: Vec<Subscription>,
}

impl HookWizard {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let at = cx.new(|cx| InputState::new(window, cx).placeholder("00123450"));
        let cave = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("000F0000");
            s.set_value(
                storage::get_string(STORED_CAVE).unwrap_or_default(),
                window,
                cx,
            );
            s
        });
        let body = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx)
                .auto_grow(10, 30)
                .placeholder("  // Your MIPS, for example:\n  lui t0, $0040\n  addiu t1, zero, 999\n  sw t1, $1234(t0)");
            s.set_value(
                storage::get_string(STORED_BODY).unwrap_or_default(),
                window,
                cx,
            );
            s
        });
        let subscriptions = vec![
            cx.subscribe(&at, |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    this.load_site(cx);
                }
            }),
            cx.subscribe(&cave, |this, cave, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    storage::set_soon(cx, STORED_CAVE, cave.read(cx).value().to_string());
                    this.watch = None;
                    this.edited(cx);
                }
            }),
            cx.subscribe(&body, |this, body, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    storage::set_soon(cx, STORED_BODY, body.read(cx).value().to_string());
                    this.edited(cx);
                }
            }),
        ];
        let stored = |key: &str, fallback: bool| {
            storage::get_string(key)
                .map(|v| v == "true")
                .unwrap_or(fallback)
        };
        Self {
            focus: cx.focus_handle(),
            at,
            cave,
            body,
            options: Options {
                save: stored(STORED_SAVE, true),
                moved_first: stored(STORED_FIRST, false),
            },
            seen_request: 0,
            site: None,
            site_loads: 0,
            runs: Vec::new(),
            searching: false,
            search_error: None,
            watch: None,
            compiled: None,
            compiling: false,
            edits: 0,
            status: None,
            width: Rc::new(Cell::new(1200.)),
            _subscriptions: subscriptions,
        }
    }

    fn at_address(&self, cx: &App) -> Option<u32> {
        hooks::parse_address(&self.at.read(cx).value())
    }

    fn cave_address(&self, cx: &App) -> Option<u32> {
        hooks::parse_address(&self.cave.read(cx).value())
    }

    /// The hook the site takes, when it is read and can take one.
    fn kind(&self) -> Option<(Site, Kind)> {
        let site = self.site.as_ref()?.as_ref().ok()?;
        Some((site.clone(), hooks::kind(site).ok()?))
    }

    /// The script for what is typed now, when there is a hook and a cave.
    fn script(&self, cx: &App) -> Option<String> {
        let (site, kind) = self.kind()?;
        let cave = self.cave_address(cx)?;
        Some(hooks::script(
            &site,
            kind,
            cave,
            self.options,
            &self.body.read(cx).value(),
        ))
    }

    /// The EE: the CPU whose code space is hooked.
    fn cpu(cx: &App) -> Option<pb::Cpu> {
        let d = target::description(cx)?;
        d.cpus
            .iter()
            .find(|c| c.id == "ee")
            .or(d.cpus.first())
            .cloned()
    }

    /// Reads the instructions before, at and after the hook address.
    fn load_site(&mut self, cx: &mut Context<Self>) {
        self.site_loads += 1;
        let mine = self.site_loads;
        self.edited(cx);
        let Some(at) = self.at_address(cx) else {
            self.site = None;
            return;
        };
        let Some(cpu) = Self::cpu(cx) else {
            self.site = Some(Err(
                "Start the game: the hook is read from its memory.".into()
            ));
            return;
        };
        let request = pb::DisassembleRequest {
            cpu: cpu.id.clone(),
            address: Some(pb::Address {
                space: cpu.code_space.clone(),
                address: u64::from(at.wrapping_sub(4)),
            }),
            count: 3,
            before: 0,
            ..Default::default()
        };
        let Some(task) = super::memory_dump::disassemble(cx, request) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let result = match task.await {
                Ok(Ok(reply)) => site_of(at, &reply.into_inner().instructions),
                Ok(Err(status)) => Err(cdp::describe(&status)),
                Err(e) => Err(e),
            };
            let _ = this.update(cx, |this, cx| {
                if mine == this.site_loads {
                    this.site = Some(result);
                    this.edited(cx);
                }
            });
        })
        .detach();
    }

    /// Something the script depends on changed: compile it again once typing settles.
    fn edited(&mut self, cx: &mut Context<Self>) {
        self.edits += 1;
        let mine = self.edits;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            let _ = this.update(cx, |this, cx| {
                if mine == this.edits {
                    this.compile(cx);
                }
            });
        })
        .detach();
    }

    fn compile(&mut self, cx: &mut Context<Self>) {
        let Some(script) = self.script(cx) else {
            self.compiled = None;
            cx.notify();
            return;
        };
        if self.compiled.as_ref().is_some_and(|(s, _)| *s == script) {
            return;
        }
        self.compiling = true;
        cx.notify();
        let weak = cx.entity().downgrade();
        let source = script.clone();
        cheats::compile(cx, source, move |result, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.compiling = false;
                // A newer script may be on its way; this one is still what was compiled.
                this.compiled = Some((script, result));
                cx.notify();
            });
        });
    }

    fn set_option(&mut self, save: Option<bool>, first: Option<bool>, cx: &mut Context<Self>) {
        if let Some(v) = save {
            self.options.save = v;
            storage::set(STORED_SAVE, v.to_string());
        }
        if let Some(v) = first {
            self.options.moved_first = v;
            storage::set(STORED_FIRST, v.to_string());
        }
        self.edited(cx);
    }

    /// Looks for runs of zeros in EE RAM.
    fn find_free_space(&mut self, cx: &mut Context<Self>) {
        if !target::is_connected(cx) {
            self.search_error = Some("Start the game to search its memory.".into());
            cx.notify();
            return;
        }
        self.searching = true;
        self.search_error = None;
        self.runs.clear();
        cx.notify();
        let weak = cx.entity().downgrade();
        free_space(cx, move |runs, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.searching = false;
                match runs {
                    Ok(runs) => this.runs = runs,
                    Err(e) => this.search_error = Some(e),
                }
                cx.notify();
            });
        });
    }

    fn use_run(&mut self, run: FreeRun, window: &mut Window, cx: &mut Context<Self>) {
        self.cave.update(cx, |s, cx| {
            s.set_value(format!("{:08X}", run.address), window, cx)
        });
    }

    /// The bytes Watch It traces: what the script puts in the cave, at least 256.
    fn cave_length(&self, cx: &App) -> u32 {
        let used = match (&self.compiled, self.kind(), self.cave_address(cx)) {
            (Some((_, r)), Some((site, kind)), Some(cave)) => hooks::cave_bytes(
                &r.codes
                    .iter()
                    .map(|(c, _)| (c.code, c.value))
                    .collect::<Vec<_>>(),
                site.at,
                kind,
                cave,
            ),
            _ => 0,
        };
        used.max(0x100)
    }

    /// Traces the cave while the game plays: any access means something else uses it.
    fn watch(&mut self, cx: &mut Context<Self>) {
        let (Some(conn), Some(cave)) = (target::connection(cx), self.cave_address(cx)) else {
            return;
        };
        if !target::has_capability(cx, "trace.access") {
            self.watch = Some(Watch::Failed(
                "This emulator cannot trace memory accesses.".into(),
            ));
            cx.notify();
            return;
        }
        let length = self.cave_length(cx);
        self.watch = Some(Watch::Watching);
        cx.notify();
        let paused = target::is_paused(cx);
        let range = pb::AddressRange {
            space: "ee-ram".into(),
            address: u64::from(cave & hooks::EE_MASK),
            length: u64::from(length),
        };
        cx.spawn(async move |this, cx| {
            let c = conn.clone();
            let started = cdp::run(async move {
                c.trace_client()
                    .start(pb::StartTraceRequest {
                        kind: pb::TraceKind::Access as i32,
                        cpus: Vec::new(),
                        ranges: vec![range],
                        limit: 0,
                    })
                    .await
            })
            .await;
            let id = match started {
                Ok(Ok(r)) => r.into_inner().id,
                Ok(Err(s)) => return finish(this, cx, Watch::Failed(cdp::describe(&s))),
                Err(e) => return finish(this, cx, Watch::Failed(e)),
            };
            cx.background_executor().timer(WATCH).await;
            let result = cdp::run(async move {
                let total = conn
                    .trace_client()
                    .stop(pb::StopTraceRequest { id: id.clone() })
                    .await?
                    .into_inner()
                    .records;
                let mut first = None;
                if total > 0 {
                    let mut stream = conn
                        .trace_client()
                        .records(pb::TraceRecordsRequest {
                            id,
                            offset: 0,
                            limit: 1,
                        })
                        .await?
                        .into_inner();
                    if let Some(r) = stream.next().await {
                        first = Some(r?);
                    }
                }
                Ok(tonic::Response::new((total, first)))
            })
            .await;
            let watch = match result {
                Ok(Ok(r)) => match r.into_inner() {
                    (0, _) if paused => Watch::Failed(
                        "The game was paused, so nothing ran: resume it and watch again.".into(),
                    ),
                    (0, _) => Watch::Quiet,
                    (count, first) => Watch::Used {
                        count,
                        pc: first.as_ref().map(|r| r.pc).unwrap_or(0),
                        write: first
                            .and_then(|r| r.access)
                            .map(|a| a.write)
                            .unwrap_or(false),
                    },
                },
                Ok(Err(s)) => Watch::Failed(cdp::describe(&s)),
                Err(e) => Watch::Failed(e),
            };
            finish(this, cx, watch);
        })
        .detach();

        fn finish(this: gpui_kit::WeakEntity<HookWizard>, cx: &mut gpui_kit::AsyncApp, w: Watch) {
            let _ = this.update(cx, |this, cx| {
                this.watch = Some(w);
                cx.notify();
            });
        }
    }

    /// The compiled script's codes, when it compiled without errors.
    fn codes(&self, cx: &App) -> Option<Vec<cheats::Code>> {
        let (script, result) = self.compiled.as_ref()?;
        (Some(script) == self.script(cx).as_ref() && !result.errors && !result.codes.is_empty())
            .then(|| result.codes.iter().map(|(c, _)| *c).collect())
    }

    fn name(&self) -> String {
        match self.kind() {
            Some((site, kind)) => format!("{} at {:08X}", kind.title(), site.at),
            None => "Hook".into(),
        }
    }

    fn add_to_cheats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(script) = self.script(cx) else {
            return;
        };
        cheats::add_cheats(
            cx,
            vec![cheats::Cheat {
                name: self.name(),
                enabled: false,
                source: script,
                ..Default::default()
            }],
        );
        self.status = Some((
            "Added to the cheat list, off until you turn it on.".into(),
            false,
        ));
        cx.notify();
        crate::platform::commands::execute("console.cheatManager", window, cx);
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let Some(codes) = self.codes(cx) else {
            return;
        };
        let weak = cx.entity().downgrade();
        cheats::send_to_engine(cx, ENGINE_NAME.into(), codes, move |result, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.status = Some(match result {
                    Ok(m) => (format!("{m} Remove takes the hook out again."), false),
                    Err(e) => (e, true),
                });
                cx.notify();
            });
        });
    }

    fn remove(&mut self, cx: &mut Context<Self>) {
        cheats::remove_from_engine(cx, ENGINE_NAME.into());
        self.status = Some((
            "The cheat engine no longer writes the hook. What it wrote stays in memory until the game writes over it or restarts."
                .into(),
            false,
        ));
        cx.notify();
    }
}

/// The site from three disassembled instructions starting 4 bytes before `at`.
/// EE RAM past the kernel (from `SEARCH_FROM`), read in chunks; `done` gets where it starts and the bytes.
pub(super) fn read_ee_ram(
    cx: &mut App,
    done: impl FnOnce(Result<(u32, Vec<u8>), String>, &mut App) + 'static,
) {
    let Some(conn) = target::connection(cx) else {
        done(Err("Start the game to search its memory.".into()), cx);
        return;
    };
    cx.spawn(async move |cx: &mut gpui_kit::AsyncApp| {
        let mut data = Vec::with_capacity((SEARCH_TO - SEARCH_FROM) as usize);
        let mut at = SEARCH_FROM;
        let mut failed = None;
        while at < SEARCH_TO {
            let length = CHUNK.min(SEARCH_TO - at);
            let request = pb::ReadMemoryRequest {
                range: Some(pb::AddressRange {
                    space: "ee-ram".into(),
                    address: u64::from(at),
                    length: u64::from(length),
                }),
                peek: true,
            };
            let c = conn.clone();
            match cdp::run(async move { c.memory_client().read(request).await }).await {
                Ok(Ok(reply)) => {
                    let mut bytes = reply.into_inner().data;
                    bytes.resize(length as usize, 0xff);
                    data.extend_from_slice(&bytes);
                }
                Ok(Err(s)) => {
                    failed = Some(cdp::describe(&s));
                    break;
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
            at += length;
        }
        let result = match failed {
            Some(e) => Err(e),
            None => Ok((SEARCH_FROM, data)),
        };
        cx.update(|cx| done(result, cx));
    })
    .detach();
}

/// Runs of zeros in EE RAM of 1 KB or more, largest first (or why none came back).
pub(super) fn free_space(
    cx: &mut App,
    done: impl FnOnce(Result<Vec<FreeRun>, String>, &mut App) + 'static,
) {
    read_ee_ram(cx, move |read, cx| {
        let (base, data) = match read {
            Ok(r) => r,
            Err(e) => return done(Err(e), cx),
        };
        let task = cx
            .background_executor()
            .spawn(async move { hooks::free_runs(base, &data, MIN_RUN, 12) });
        cx.spawn(async move |cx: &mut gpui_kit::AsyncApp| {
            let runs = task.await;
            cx.update(|cx| {
                done(
                    if runs.is_empty() {
                        Err("No free run of 1 KB or more was found.".into())
                    } else {
                        Ok(runs)
                    },
                    cx,
                )
            });
        })
        .detach();
    });
}

fn site_of(at: u32, instructions: &[pb::Instruction]) -> Result<Site, String> {
    let find = |address: u32| {
        instructions
            .iter()
            .find(|i| i.address == u64::from(address))
    };
    let word = |i: &pb::Instruction| -> Option<u32> {
        Some(u32::from_le_bytes(i.bytes.get(..4)?.try_into().ok()?))
    };
    let this = find(at).ok_or("Nothing can be read at this address.")?;
    let next = find(at.wrapping_add(4)).ok_or("Nothing can be read after this address.")?;
    Ok(Site {
        at,
        before: find(at.wrapping_sub(4)).and_then(word).unwrap_or(0),
        word: word(this).ok_or("Nothing can be read at this address.")?,
        next: word(next).ok_or("Nothing can be read after this address.")?,
        word_text: this.text.clone(),
        next_text: next.text.clone(),
    })
}

pub(super) fn tool(
    id: &'static str,
    glyph: Glyph,
    label: &'static str,
    enabled: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .py(px(2.))
        .rounded(px(3.))
        .when(enabled, |d| {
            d.cursor_pointer().hover(|s| s.bg(theme::toolbar_hover()))
        })
        .when(!enabled, |d| d.opacity(0.5))
        .child(icon(glyph, px(14.)))
        .child(label)
}

pub(super) fn heading(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
        .child(text.into())
}

pub(super) fn note(text: impl Into<SharedString>, colour: Option<u32>) -> gpui_kit::Div {
    div()
        .text_size(px(12.))
        .line_height(gpui_kit::relative(1.4))
        .text_color(colour.map(rgb).unwrap_or(theme::description_foreground()))
        .child(text.into())
}

fn toggle(
    id: &'static str,
    on: bool,
    label: &'static str,
    tip: &'static str,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .child(
            div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .border_1()
                .border_color(theme::input_border())
                .bg(theme::input_bg())
                .when(on, |d| d.child(icon(icons::CHECK, px(14.)))),
        )
        .child(label)
        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
}

pub(super) fn size_text(bytes: u32) -> String {
    if bytes >= 0x10_0000 {
        format!("{:.1} MB", f64::from(bytes) / f64::from(0x10_0000))
    } else if bytes >= 0x400 {
        format!("{} KB", bytes / 0x400)
    } else {
        format!("{bytes} bytes")
    }
}

impl Focusable for HookWizard {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl HookWizard {
    fn render_site(&self, cx: &App) -> AnyElement {
        let Some(site) = &self.site else {
            return note(
                "Right-click an instruction in Disassembly and choose Hook Here, or type its address.",
                None,
            )
            .into_any_element();
        };
        let site = match site {
            Ok(s) => s,
            Err(e) => return note(e.clone(), Some(ERROR)).into_any_element(),
        };
        let line = |address: u32, text: &str, strong: bool| {
            div()
                .flex()
                .gap(px(12.))
                .font_family("Consolas")
                .text_size(px(12.))
                .when(!strong, |d| d.text_color(theme::description_foreground()))
                .child(format!("{address:08X}"))
                .child(text.to_owned())
        };
        let mut out = div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(line(site.at, &site.word_text, true))
            .child(line(site.at.wrapping_add(4), &site.next_text, false));
        out = match hooks::kind(site) {
            Ok(kind) => {
                let cave = self.cave_address(cx);
                out.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .pt(px(4.))
                        .text_color(rgb(GOOD))
                        .child(icon(icons::PASS, px(14.)))
                        .child(kind.title()),
                )
                .child(note(
                    match cave {
                        Some(cave) => hooks::explain(site, kind, cave),
                        None => hooks::explain(site, kind, 0)
                            .replace("00000000", "the address you choose"),
                    },
                    None,
                ))
            }
            Err(e) => out.child(note(e, Some(ERROR))),
        };
        out.into_any_element()
    }

    fn render_cave(&self, cx: &mut Context<Self>) -> AnyElement {
        let connected = target::is_connected(cx);
        let has_cave = self.cave_address(cx).is_some();
        let mut out = div().flex().flex_col().gap(px(6.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().w(px(120.)).flex_none().child(Input::new(&self.cave).small()))
                .child(
                    tool("hook-find", icons::SEARCH, "Find Free Space", connected && !self.searching)
                        .tooltip(|w, cx| {
                            Tooltip::new("Look for runs of zeros in EE RAM").build(w, cx)
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if connected && !this.searching {
                                this.find_free_space(cx)
                            }
                        })),
                )
                .child(
                    tool(
                        "hook-watch",
                        icons::EYE,
                        "Watch It",
                        connected && has_cave && self.watch != Some(Watch::Watching),
                    )
                    .tooltip(|w, cx| {
                        Tooltip::new(
                            "Trace the place for 10 seconds while the game plays: nothing else should read or write it",
                        )
                        .build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if connected && has_cave && this.watch != Some(Watch::Watching) {
                            this.watch(cx)
                        }
                    })),
                ),
        );
        if self.searching {
            out = out.child(note("Reading EE RAM…", None));
        }
        if let Some(e) = &self.search_error {
            out = out.child(note(e.clone(), Some(ERROR)));
        }
        if let Some(w) = &self.watch {
            out = out.child(match w {
                Watch::Watching => note("Watching for 10 seconds: keep the game playing…", None),
                Watch::Quiet => note(
                    "Nothing read or wrote here in 10 seconds of play. Watch again in other parts of the game to be surer.",
                    Some(GOOD),
                ),
                Watch::Used { count, pc, write } => note(
                    format!(
                        "The game uses this memory: {count} accesses, the first a {} by the instruction at {pc:08X}. Choose another place.",
                        if *write { "write" } else { "read" }
                    ),
                    Some(ERROR),
                ),
                Watch::Failed(e) => note(e.clone(), Some(WARN)),
            });
        }
        if !self.runs.is_empty() {
            let mut list = div()
                .id("hook-runs")
                .flex()
                .flex_col()
                .max_h(px(160.))
                .overflow_y_scroll()
                .rounded(px(2.))
                .border_1()
                .border_color(rgba(0xffffff1a));
            let chosen = self.cave_address(cx);
            for (i, run) in self.runs.iter().copied().enumerate() {
                list = list.child(
                    div()
                        .id(("hook-run", i))
                        .flex()
                        .gap(px(12.))
                        .px(px(6.))
                        .py(px(2.))
                        .cursor_pointer()
                        .font_family("Consolas")
                        .text_size(px(12.))
                        .hover(|s| s.bg(theme::list_hover()))
                        .when(chosen == Some(run.address), |d| {
                            d.bg(theme::list_inactive_selection())
                        })
                        .child(format!("{:08X}", run.address))
                        .child(
                            div()
                                .text_color(theme::description_foreground())
                                .child(size_text(run.length)),
                        )
                        .when(run.address >= STACK_AREA, |d| {
                            d.child(div().text_color(rgb(WARN)).child("near the stack"))
                        })
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.use_run(run, window, cx)),
                        ),
                );
            }
            out = out
                .child(list)
                .child(note(
                    "Zeros can still be memory the game fills later (the heap, the stack near the top): Watch It before trusting a place.",
                    None,
                ));
        }
        out.into_any_element()
    }

    fn render_result(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let script = self.script(cx);
        let current = self
            .compiled
            .as_ref()
            .filter(|(s, _)| Some(s) == script.as_ref())
            .map(|(_, r)| r.clone());
        let codes = self.codes(cx);
        let connected = target::is_connected(cx);
        let (status, colour): (String, Option<u32>) = match (&script, &current) {
            (None, _) => ("Choose a hook and a place for your code.".into(), None),
            (Some(_), None) => ("Compiling…".into(), None),
            (Some(_), Some(r)) if r.errors => (
                format!(
                    "{} in the script",
                    cheats::plural(r.diagnostics.iter().filter(|d| d.error).count(), "error")
                ),
                Some(ERROR),
            ),
            (Some(_), Some(r)) => {
                let used = match (self.kind(), self.cave_address(cx)) {
                    (Some((site, kind)), Some(cave)) => hooks::cave_bytes(
                        &r.codes
                            .iter()
                            .map(|(c, _)| (c.code, c.value))
                            .collect::<Vec<_>>(),
                        site.at,
                        kind,
                        cave,
                    ),
                    _ => 0,
                };
                let room = self
                    .cave_address(cx)
                    .and_then(|cave| self.runs.iter().find(|r| r.address == cave))
                    .map(|r| r.length);
                match room {
                    Some(room) if used > room => (
                        format!(
                            "{}; your code needs {} but the free run has {}",
                            cheats::plural(r.codes.len(), "code"),
                            size_text(used),
                            size_text(room)
                        ),
                        Some(ERROR),
                    ),
                    _ => (
                        format!(
                            "{}, {} of code at the cave",
                            cheats::plural(r.codes.len(), "code"),
                            size_text(used)
                        ),
                        Some(GOOD),
                    ),
                }
            }
        };
        let has_script = script.is_some();
        let has_codes = codes.is_some();
        let script_text = script.clone().unwrap_or_default();
        let codes_text = codes
            .as_ref()
            .map(|c| {
                c.iter()
                    .map(cheats::code_text)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        let status_line = div()
            .text_color(colour.map(rgb).unwrap_or(theme::description_foreground()))
            .child(status);
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(heading("Script"))
            .child(div().flex_1())
            .child(
                tool("hook-copy-script", icons::COPY, "Copy Script", has_script).on_click(
                    move |_, _, cx| {
                        if !script_text.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(script_text.clone()));
                            output::log(cx, "Copied the hook's script.");
                        }
                    },
                ),
            )
            .child(
                tool("hook-copy-codes", icons::COPY, "Copy Codes", has_codes).on_click(
                    move |_, _, cx| {
                        if !codes_text.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(codes_text.clone()));
                            output::log(cx, "Copied the hook's codes.");
                        }
                    },
                ),
            )
            .child(
                tool("hook-add", icons::ADD, "Add to Cheats", has_script)
                    .tooltip(|w, cx| {
                        Tooltip::new("Add the script to the game's cheat list").build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if has_script {
                            this.add_to_cheats(window, cx)
                        }
                    })),
            )
            .child(
                tool(
                    "hook-apply",
                    icons::PLAY,
                    "Apply Now",
                    has_codes && connected,
                )
                .tooltip(|w, cx| {
                    Tooltip::new(
                        "Send the codes to the cheat engine, which writes them every frame",
                    )
                    .build(w, cx)
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    if has_codes && connected {
                        this.apply(cx)
                    }
                })),
            )
            .child(
                tool("hook-remove", icons::CLEAR_ALL, "Remove", connected)
                    .tooltip(|w, cx| {
                        Tooltip::new("Stop the cheat engine writing the hook").build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if connected {
                            this.remove(cx)
                        }
                    })),
            );
        // The jump the hook writes is followed in memory by the game's own delay slot, which the script cannot see.
        let jump_line = script.as_deref().map(hooks::jump_line).unwrap_or(0);
        let errors: Vec<AnyElement> = current
            .iter()
            .flat_map(|r| r.diagnostics.iter())
            .filter(|d| {
                d.error || !(d.line as usize == jump_line && d.message.contains("delay slot"))
            })
            .map(|d| {
                note(
                    format!("Line {}: {}", d.line, d.message),
                    Some(if d.error { ERROR } else { WARN }),
                )
                .into_any_element()
            })
            .collect();
        let body = div()
            .id("hook-script")
            .when(narrow, |d| d.h(px(380.)).flex_none())
            .when(!narrow, |d| d.flex_1().min_h_0())
            .overflow_y_scroll()
            .p(px(8.))
            .rounded(px(2.))
            .bg(rgb(0x181818))
            .font_family("Consolas")
            .text_size(px(12.))
            .children(
                script
                    .unwrap_or_default()
                    .lines()
                    .enumerate()
                    .map(|(i, l)| {
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(
                                div()
                                    .w(px(24.))
                                    .flex_none()
                                    .text_color(rgb(0x6e7681))
                                    .child(format!("{}", i + 1)),
                            )
                            .child(div().whitespace_nowrap().child(l.replace(' ', "\u{a0}")))
                    })
                    .collect::<Vec<_>>(),
            );
        div()
            .flex()
            .flex_col()
            .when(!narrow, |d| d.flex_1().min_h_0())
            .gap(px(6.))
            .child(toolbar)
            .child(status_line)
            .when_some(self.status.clone(), |d, (text, bad)| {
                d.child(note(text, Some(if bad { ERROR } else { GOOD })))
            })
            .children(errors)
            .child(body)
            .into_any_element()
    }
}

impl Render for HookWizard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some((address, serial)) = cx.try_global::<Request>().and_then(|r| r.0)
            && serial > self.seen_request
        {
            self.seen_request = serial;
            self.at.update(cx, |s, cx| {
                s.set_value(format!("{address:08X}"), window, cx)
            });
            self.load_site(cx);
        }
        let narrow = self.width.get() < 900.;
        let instruction_hook = matches!(self.kind(), Some((_, Kind::Instruction)));
        let (save, first) = (self.options.save, self.options.moved_first);

        let form = div()
            .id("hook-form")
            .flex()
            .flex_col()
            .when(!narrow, |d| d.w(px(440.)).flex_none().overflow_y_scroll())
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(heading("1. Hook at"))
                    .child(div().w(px(120.)).child(Input::new(&self.at).small()))
                    .child(self.render_site(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(heading("2. Your code at"))
                    .child(self.render_cave(cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(heading("3. Options"))
                    .child(
                        toggle(
                            "hook-save",
                            save,
                            "Save and restore registers",
                            "v0-v1, a0-a3, t0-t9 and ra, on the stack: your code can use them and call functions. Turn it off when your code is meant to change a register the game reads next.",
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.set_option(Some(!save), None, cx))),
                    )
                    .when(instruction_hook, |d| {
                        d.child(
                            toggle(
                                "hook-first",
                                first,
                                "Run the moved instructions before my code",
                                "Your code then sees what they did (a value they loaded); otherwise it runs first and they see what it did.",
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.set_option(None, Some(!first), cx))),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(heading("4. Your code"))
                    .child(
                        div()
                            .rounded(px(2.))
                            .border_1()
                            .border_color(theme::input_border())
                            .bg(theme::input_bg())
                            .font_family("Consolas")
                            .child(Textarea::new(&self.body).appearance(false)),
                    )
                    .child(note(
                        "Code Designer Script: instructions, labels (name: and :name), setreg, hexcode… The wizard adds the rest.",
                        None,
                    )),
            );

        let width = self.width.clone();
        div()
            .id("hook-wizard")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .child(
                gpui_kit::canvas(
                    move |b, window, _| {
                        let w = f32::from(b.size.width);
                        // Crossing the line between narrow and wide lays the tab out again.
                        if (w < 900.) != (width.get() < 900.) {
                            window.refresh();
                        }
                        width.set(w);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .flex()
            .flex_col()
            .gap(px(14.))
            .p(px(18.))
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground())
            .child(
                div()
                    .flex()
                    .items_baseline()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("Hook Wizard"),
                    )
                    .child(div().text_color(theme::description_foreground()).child(
                        "Makes the game run your code: it jumps to it from an instruction you choose, and comes back.",
                    )),
            )
            .child(if narrow {
                div()
                    .id("hook-columns")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .gap(px(18.))
                    .overflow_y_scroll()
                    .child(form)
                    .child(self.render_result(true, cx))
            } else {
                div()
                    .id("hook-columns")
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(18.))
                    .child(form)
                    .child(div().flex().flex_col().flex_1().min_w_0().min_h_0().child(self.render_result(false, cx)))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instruction(address: u64, word: u32, text: &str) -> pb::Instruction {
        pb::Instruction {
            address,
            bytes: word.to_le_bytes().to_vec(),
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn reads_the_site_from_the_listing() {
        let lines = [
            instruction(0x10_000c, 0x2484_0001, "addiu a0, a0, 1"),
            instruction(0x10_0010, 0x0c04_0000, "jal 0x00100000"),
            instruction(0x10_0014, 0, "nop"),
        ];
        let site = site_of(0x10_0010, &lines).unwrap();
        assert_eq!(
            (site.before, site.word, site.next),
            (0x2484_0001, 0x0c04_0000, 0)
        );
        assert_eq!(site.word_text, "jal 0x00100000");
        assert!(site_of(0x20_0000, &lines).is_err());
        assert_eq!(size_text(0x800), "2 KB");
        assert_eq!(size_text(0x18_0000), "1.5 MB");
    }
}
