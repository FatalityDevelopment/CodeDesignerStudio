//! The Address Editor, as Code Designer Studio's (`edit-overlay.component.ts`): a double-click on a line of the
//! Disassembly opens it over the listing, with three tabs. Edit changes the instruction (typed as an instruction or
//! as bytes, each filling the other), its label and its comment; History shows what the address held in each of the
//! game's snapshots; References lists what refers to it, and a click goes there.

use std::{sync::Arc, time::Duration};

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, Rgba,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    component::input::{Input, InputEvent, InputState},
    div,
    prelude::FluentBuilder,
    px, rgba,
};

use super::{
    cdp::{self, pb},
    disasm_search as search,
    disassembly::{
        c, cd_tab, edit_bytes_text, has_capability, operand_tokens, panel_border, parse_edit_bytes,
        widget_bg,
    },
    label_sets,
    labels::{self, label_address, label_text},
    memory_dump, snapshots, target,
};
use crate::{base::icons, platform::code_colors, theme, workbench::page::tool};

/// References whose instructions are read, at most.
const REFS_SHOWN: usize = 500;
/// How far before a reference its function's label is looked for.
const FUNCTION_REACH: u64 = 0x4000;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Edit,
    History,
    References,
}

/// What the Address Editor asks of the Disassembly holding it.
pub enum AddressEvent {
    Close,
    /// Write these bytes (Save, when they changed).
    Write(pb::WriteMemoryRequest),
    GoTo(u64),
}

/// What an address held in one snapshot.
struct Past {
    name: String,
    when: String,
    bytes: Vec<u8>,
    text: String,
}

/// One thing referring to the address.
struct Reference {
    address: u64,
    kind: &'static str,
    text: String,
    function: Option<String>,
}

pub struct AddressEditor {
    focus: FocusHandle,
    cpu: pb::Cpu,
    address: u64,
    digits: usize,
    original: Vec<u8>,
    current: String,
    tab: Tab,
    instruction: Entity<InputState>,
    bytes: Entity<InputState>,
    label: Entity<InputState>,
    comment: Entity<InputState>,
    status: Option<(String, bool)>,
    serial: u64,
    can_label: bool,
    history: Vec<Past>,
    history_note: Option<String>,
    refs: Option<search::Running>,
    refs_state: Option<search::State>,
    refs_scope: String,
    references: Vec<Reference>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<AddressEvent> for AddressEditor {}

impl Focusable for AddressEditor {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// The label index's address for one of the CPU's (an address's mirrors share its label).
fn label_key(cx: &App, space: &str, address: u64) -> u64 {
    target::description(cx)
        .map(|d| label_address(d, space, address))
        .unwrap_or(address)
}

/// What kind of reference a line is: a call, a jump, a built address, or a data word holding the target.
fn reference_kind(mnemonic: &str, word: Option<u32>, target: u64) -> &'static str {
    if word.is_some_and(|w| u64::from(w) == target) {
        return "Pointer";
    }
    match mnemonic.to_lowercase().as_str() {
        "jal" | "jalr" | "bal" | "call" => "Call",
        "lui" => "Address",
        m if m.starts_with('j') => "Jump",
        _ => "Reference",
    }
}

/// The word an instruction's bytes make, for a 4-byte one.
fn word_of(bytes: &[u8], big_endian: bool) -> Option<u32> {
    let b: [u8; 4] = bytes.try_into().ok()?;
    Some(if big_endian {
        u32::from_be_bytes(b)
    } else {
        u32::from_le_bytes(b)
    })
}

impl AddressEditor {
    pub fn new(
        cpu: pb::Cpu,
        line: &pb::Instruction,
        digits: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let address = line.address;
        let current = format!("{} {}", line.mnemonic, line.operands)
            .trim()
            .to_owned();
        let can_label = !cpu.code_space.is_empty();
        let key = label_key(cx, &cpu.code_space, address);
        let own = can_label
            .then(|| label_sets::user_label_at(cx, &cpu.code_space, key))
            .flatten();
        let bytes_text = edit_bytes_text(&line.bytes, cpu.big_endian, &cpu.isa);
        let instruction =
            cx.new(|cx| InputState::new(window, cx).placeholder("e.g. addiu v0, zero, 5"));
        let bytes = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. 24020005"));
        let label = cx.new(|cx| {
            InputState::new(window, cx).placeholder(if can_label {
                "Label name (empty: none)"
            } else {
                "No labels for this processor"
            })
        });
        let comment =
            cx.new(|cx| InputState::new(window, cx).placeholder("Comment (kept with the label)"));
        let subscriptions = vec![
            cx.subscribe_in(
                &instruction,
                window,
                |this, state, event: &InputEvent, window, cx| match event {
                    InputEvent::Change if state.focus_handle(cx).is_focused(window) => {
                        this.changed(false, window, cx)
                    }
                    InputEvent::PressEnter { .. } => {
                        this.bytes.update(cx, |s, cx| s.focus(window, cx))
                    }
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &bytes,
                window,
                |this, state, event: &InputEvent, window, cx| match event {
                    InputEvent::Change if state.focus_handle(cx).is_focused(window) => {
                        this.changed(true, window, cx)
                    }
                    InputEvent::PressEnter { .. } => this.save(window, cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(&label, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save(window, cx)
                }
            }),
            cx.subscribe_in(
                &comment,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.save(window, cx)
                    }
                },
            ),
        ];
        let status = (!has_capability(cx, "code.assemble", Some(&cpu.id))).then(|| {
            (
                "This emulator cannot assemble: type the bytes instead.".to_owned(),
                false,
            )
        });
        let name = own.as_ref().map(|e| e.name.clone()).unwrap_or_default();
        let note = own.and_then(|e| e.comment).unwrap_or_default();
        bytes.update(cx, |s, cx| s.set_value(bytes_text, window, cx));
        label.update(cx, |s, cx| s.set_value(name, window, cx));
        comment.update(cx, |s, cx| s.set_value(note, window, cx));
        instruction.update(cx, |s, cx| {
            s.set_value(current.clone(), window, cx);
            s.focus(window, cx);
        });
        let mut this = Self {
            focus: cx.focus_handle(),
            original: line.bytes.clone(),
            cpu,
            address,
            digits,
            current,
            tab: Tab::Edit,
            instruction,
            bytes,
            label,
            comment,
            status,
            serial: 0,
            can_label,
            history: Vec::new(),
            history_note: None,
            refs: None,
            refs_state: None,
            refs_scope: String::new(),
            references: Vec::new(),
            _subscriptions: subscriptions,
        };
        this.load_history(window, cx);
        this
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.refs.take() {
            r.cancel();
        }
        cx.emit(AddressEvent::Close);
    }

    // ── Edit ────────────────────────────────────────────────────────────────

    /// One field changed: after a short pause, assemble the instruction into bytes, or disassemble the bytes.
    fn changed(&mut self, from_bytes: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.serial += 1;
        let serial = self.serial;
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.serial == serial {
                    this.translate(from_bytes, serial, window, cx);
                }
            });
        })
        .detach();
    }

    fn translate(
        &mut self,
        from_bytes: bool,
        serial: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (cpu, address) = (self.cpu.clone(), self.address);
        if from_bytes {
            let text = self.bytes.read(cx).value().to_string();
            let Some(bytes) = parse_edit_bytes(&text, cpu.big_endian, &cpu.isa) else {
                self.status = Some((
                    "The bytes are hex: a word like 24020005, or bytes like 05 00 02 24.".into(),
                    true,
                ));
                cx.notify();
                return;
            };
            let request = pb::DisassembleRequest {
                cpu: cpu.id.clone(),
                address: Some(pb::Address {
                    space: cpu.code_space.clone(),
                    address,
                }),
                count: 1,
                data: bytes,
                ..Default::default()
            };
            let Some(task) = memory_dump::disassemble(cx, request) else {
                return;
            };
            cx.spawn_in(window, async move |this, cx| {
                let result = task.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if this.serial != serial {
                        return;
                    }
                    match result {
                        Ok(Ok(reply)) => {
                            let text = reply
                                .into_inner()
                                .instructions
                                .first()
                                .map(|i| format!("{} {}", i.mnemonic, i.operands).trim().to_owned())
                                .unwrap_or_default();
                            this.status = None;
                            this.instruction
                                .update(cx, |s, cx| s.set_value(text, window, cx));
                        }
                        Ok(Err(status)) => this.status = Some((cdp::describe(&status), true)),
                        Err(e) => this.status = Some((e, true)),
                    }
                    cx.notify();
                });
            })
            .detach();
            return;
        }
        if !has_capability(cx, "code.assemble", Some(&cpu.id)) {
            return;
        }
        let source = self.instruction.read(cx).value().to_string();
        let request = pb::AssembleRequest {
            isa: cpu.isa.clone(),
            address,
            source,
            ..Default::default()
        };
        let Some(task) = memory_dump::assemble(cx, &cpu.id, request) else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.serial != serial {
                    return;
                }
                match result {
                    Ok(Ok(reply)) => {
                        let reply = reply.into_inner();
                        if reply.errors.is_empty() {
                            this.status = None;
                            let text = edit_bytes_text(&reply.data, cpu.big_endian, &cpu.isa);
                            this.bytes.update(cx, |s, cx| s.set_value(text, window, cx));
                        } else {
                            let message = reply
                                .errors
                                .iter()
                                .map(|e| {
                                    if e.column > 0 {
                                        format!("column {}: {}", e.column, e.message)
                                    } else {
                                        e.message.clone()
                                    }
                                })
                                .collect::<Vec<_>>()
                                .join("; ");
                            this.status = Some((message, true));
                        }
                    }
                    Ok(Err(status)) => this.status = Some((cdp::describe(&status), true)),
                    Err(e) => this.status = Some((e, true)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Saves the label and comment, writes the bytes when they changed, and closes.
    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let text = self.bytes.read(cx).value().to_string();
        let Some(bytes) = parse_edit_bytes(&text, self.cpu.big_endian, &self.cpu.isa) else {
            self.status = Some(("The bytes are not hex.".into(), true));
            self.tab = Tab::Edit;
            cx.notify();
            return;
        };
        if self.can_label {
            let name = self.label.read(cx).value().to_string();
            let comment = self.comment.read(cx).value().to_string();
            let space = self.cpu.code_space.clone();
            let key = label_key(cx, &space, self.address);
            let own = label_sets::user_label_at(cx, &space, key);
            let unchanged = own.as_ref().map(|e| e.name.as_str()).unwrap_or("") == name.trim()
                && own
                    .as_ref()
                    .and_then(|e| e.comment.as_deref())
                    .unwrap_or("")
                    == comment.trim();
            if !unchanged
                && let Err(e) =
                    label_sets::set_user_label_and_comment(cx, &space, key, &name, &comment)
            {
                self.status = Some((e, true));
                self.tab = Tab::Edit;
                cx.notify();
                return;
            }
        }
        if bytes != self.original {
            cx.emit(AddressEvent::Write(pb::WriteMemoryRequest {
                address: Some(pb::Address {
                    space: self.cpu.code_space.clone(),
                    address: self.address,
                }),
                data: bytes,
            }));
        }
        self.close(cx);
    }

    // ── History ─────────────────────────────────────────────────────────────

    /// What the address held in each of the game's snapshots, oldest first, each disassembled.
    fn load_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let serial = target::description(cx)
            .and_then(|d| d.game.as_ref())
            .map(|g| g.serial.clone());
        let folder = snapshots::game_folder(
            &snapshots::root(crate::contrib::files::folder(cx).as_deref()),
            serial.as_deref(),
        );
        let list = snapshots::list(&folder);
        if list.is_empty() {
            self.history_note =
                Some("This game has no snapshots: take some in Snapshot Manager.".into());
            return;
        }
        let length = (self.original.len() as u64).max(1);
        let space = self.cpu.code_space.clone();
        let mut rows = snapshots::address_history(&list, &space, self.address, length);
        if rows.is_empty() {
            // Snapshots keep RAM ("ee-ram"); the CPU sees it through its own space and mirrors.
            let at = label_key(cx, &space, self.address);
            let ram = list
                .iter()
                .flat_map(|s| s.regions.iter())
                .find(|r| at >= r.address && at + length <= r.address + r.length)
                .map(|r| r.space.clone());
            if let Some(ram) = ram {
                rows = snapshots::address_history(&list, &ram, at, length);
            }
        }
        if rows.is_empty() {
            self.history_note = Some("No snapshot of this game holds this address.".into());
            return;
        }
        // Newest first, as the listing reads.
        rows.reverse();
        self.history = rows
            .into_iter()
            .map(|(s, bytes)| Past {
                name: s.name.clone(),
                when: snapshots::local_stamp(s.taken),
                bytes,
                text: String::new(),
            })
            .collect();
        let tasks: Vec<_> = self
            .history
            .iter()
            .map(|p| {
                memory_dump::disassemble(
                    cx,
                    pb::DisassembleRequest {
                        cpu: self.cpu.id.clone(),
                        address: Some(pb::Address {
                            space: space.clone(),
                            address: self.address,
                        }),
                        count: 1,
                        data: p.bytes.clone(),
                        ..Default::default()
                    },
                )
            })
            .collect();
        cx.spawn_in(window, async move |this, cx| {
            for (i, task) in tasks.into_iter().enumerate() {
                let Some(task) = task else { continue };
                let Ok(Ok(reply)) = task.await else { continue };
                let text = reply
                    .into_inner()
                    .instructions
                    .first()
                    .map(|i| format!("{} {}", i.mnemonic, i.operands).trim().to_owned())
                    .unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    if let Some(p) = this.history.get_mut(i) {
                        p.text = text;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    // ── References ──────────────────────────────────────────────────────────

    fn show_references(&mut self, cx: &mut Context<Self>) {
        self.tab = Tab::References;
        if self.refs_state.is_none() {
            self.find_references(cx);
        }
        cx.notify();
    }

    /// Scans the memory around the address for what refers to it (as Find References), then reads each one.
    fn find_references(&mut self, cx: &mut Context<Self>) {
        let fail = |this: &mut Self, e: &str| {
            this.refs_state = Some(search::State {
                progress: 1.,
                done: true,
                error: Some(e.to_owned()),
                ..Default::default()
            });
        };
        let (Some(d), Some(cdp)) = (target::description(cx).cloned(), target::connection(cx))
        else {
            fail(self, "References are found in a running emulator's memory.");
            return;
        };
        let Some((start, length, name)) =
            search::search_range(&d, &self.cpu.code_space, self.address)
        else {
            fail(self, "Nothing around this address can be searched.");
            return;
        };
        self.refs_scope = name;
        let digits = self.digits;
        let running = search::start(
            cdp,
            search::Request {
                cpu: self.cpu.id.clone(),
                isa: self.cpu.isa.clone(),
                big_endian: self.cpu.big_endian,
                space: self.cpu.code_space.clone(),
                start,
                length,
                mode: search::Mode::Refs,
                query: format!("0x{:0digits$X}", self.address),
                instruction_size: 4,
                labels: Vec::new(),
                server_search: false,
            },
        );
        self.refs_state = Some(running.snapshot());
        self.refs = Some(running.clone());
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let state = running.snapshot();
                let alive = this.update(cx, |this, cx| {
                    let mine = this
                        .refs
                        .as_ref()
                        .is_some_and(|r| Arc::ptr_eq(&r.state, &running.state));
                    if mine {
                        this.refs_state = Some(state.clone());
                        if state.done {
                            this.read_references(&state.matches, cx);
                        }
                        cx.notify();
                    }
                    mine
                });
                if !matches!(alive, Ok(true)) || state.done {
                    break;
                }
            }
        })
        .detach();
    }

    /// Reads the instruction at each reference, and the function it is in.
    fn read_references(&mut self, matches: &[u64], cx: &mut Context<Self>) {
        let space = self.cpu.code_space.clone();
        let index = labels::labels(cx);
        self.references = matches
            .iter()
            .take(REFS_SHOWN)
            .map(|&address| Reference {
                address,
                kind: "Reference",
                text: String::new(),
                function: index
                    .and_then(|l| l.near(&space, label_key(cx, &space, address), FUNCTION_REACH))
                    .map(|(l, o)| label_text(l, o)),
            })
            .collect();
        let tasks: Vec<_> = self
            .references
            .iter()
            .map(|r| {
                memory_dump::disassemble(
                    cx,
                    pb::DisassembleRequest {
                        cpu: self.cpu.id.clone(),
                        address: Some(pb::Address {
                            space: space.clone(),
                            address: r.address,
                        }),
                        count: 1,
                        ..Default::default()
                    },
                )
            })
            .collect();
        let (target, big_endian) = (self.address, self.cpu.big_endian);
        cx.spawn(async move |this, cx| {
            for (i, task) in tasks.into_iter().enumerate() {
                let Some(task) = task else { continue };
                let Ok(Ok(reply)) = task.await else { continue };
                let Some(line) = reply.into_inner().instructions.into_iter().next() else {
                    continue;
                };
                let word = word_of(&line.bytes, big_endian);
                let kind = reference_kind(&line.mnemonic, word, target);
                let text = if kind == "Pointer" {
                    format!(".word 0x{:08X}", word.unwrap_or_default())
                } else {
                    format!("{} {}", line.mnemonic, line.operands)
                        .trim()
                        .to_owned()
                };
                let _ = this.update(cx, |this, cx| {
                    if let Some(r) = this.references.get_mut(i) {
                        r.kind = kind;
                        r.text = text;
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    // ── Pieces ──────────────────────────────────────────────────────────────

    fn render_edit(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let (status, error) = self.status.clone().unwrap_or_default();
        let digits = self.digits;
        let field = |name: &'static str, input: &Entity<InputState>, mono: bool| {
            div()
                .flex()
                .flex_col()
                .gap(px(3.))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(theme::description_foreground())
                        .child(name),
                )
                .child(
                    div()
                        .when(mono, |d| d.font_family(theme::MONO_FONT))
                        .child(Input::new(input)),
                )
        };
        let summary = |name: &'static str, value: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(2.))
                .min_w_0()
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme::description_foreground())
                        .child(name.to_uppercase()),
                )
                .child(value)
        };
        let bytes_now = edit_bytes_text(&self.original, self.cpu.big_endian, &self.cpu.isa);
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .gap(px(18.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(3.))
                    .bg(rgba(0xffffff08))
                    .font_family(theme::MONO_FONT)
                    .child(summary(
                        "Address",
                        div()
                            .text_color(c(0x4fc1ff))
                            .child(format!("{:0digits$X}", self.address))
                            .into_any_element(),
                    ))
                    .child(summary("Bytes", div().child(bytes_now).into_any_element()))
                    .child(summary("Current", instruction_text(&self.current))),
            )
            .child(field("Instruction", &self.instruction, true))
            .child(field("Bytes (hex)", &self.bytes, true))
            .child(field("Label", &self.label, false))
            .child(field("Comment", &self.comment, false))
            .child(
                div()
                    .min_h(px(16.))
                    .text_size(px(11.5))
                    .text_color(if error {
                        c(0xf48771)
                    } else {
                        theme::description_foreground()
                    })
                    .child(status),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(6.))
                    .child(
                        tool(
                            "address-editor-cancel",
                            icons::CLOSE,
                            Some("Cancel".into()),
                            true,
                            false,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx))),
                    )
                    .child(
                        tool(
                            "address-editor-save",
                            icons::SAVE,
                            Some("Save".into()),
                            true,
                            true,
                        )
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, window, cx| this.save(window, cx)),
                        ),
                    ),
            )
            .into_any_element()
    }

    fn render_history(&self) -> AnyElement {
        if let Some(note) = &self.history_note {
            return note_text(note.clone());
        }
        div()
            .flex()
            .flex_col()
            .font_family(theme::MONO_FONT)
            .children(self.history.iter().map(|p| {
                let value = edit_bytes_text(&p.bytes, self.cpu.big_endian, &self.cpu.isa);
                let changed = p.bytes != self.original;
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(6.))
                    .py(px(3.))
                    .border_b_1()
                    .border_color(rgba(0xffffff0d))
                    .child(
                        div()
                            .w(px(80.))
                            .flex_none()
                            .text_color(if changed {
                                c(0xd7ba7d)
                            } else {
                                theme::foreground()
                            })
                            .child(value),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(instruction_text(&p.text)),
                    )
                    .child(
                        div()
                            .font_family(theme::UI_FONT)
                            .text_size(px(12.))
                            .child(p.name.clone()),
                    )
                    .child(
                        div()
                            .font_family(theme::UI_FONT)
                            .text_size(px(11.5))
                            .text_color(theme::description_foreground())
                            .child(p.when.clone()),
                    )
            }))
            .into_any_element()
    }

    fn render_references(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = &self.refs_state else {
            return note_text("Searching references…".into());
        };
        if let Some(e) = &state.error {
            return note_text(e.clone());
        }
        if !state.done {
            return note_text(format!(
                "Searching {} for references… {}%",
                self.refs_scope,
                (state.progress * 100.).round() as u32
            ));
        }
        if state.matches.is_empty() {
            return note_text(format!(
                "Nothing in {} refers to this address.",
                self.refs_scope
            ));
        }
        let shown = self.references.len();
        let more = state.matches.len().saturating_sub(shown);
        let digits = self.digits;
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .pb(px(6.))
                    .text_size(px(11.5))
                    .text_color(theme::description_foreground())
                    .child(format!(
                        "{}{} in {}{}. Click one to go there.",
                        state.matches.len(),
                        if state.truncated { "+" } else { "" },
                        self.refs_scope,
                        if more > 0 {
                            format!(" (the first {shown} shown)")
                        } else {
                            String::new()
                        }
                    )),
            )
            .children(self.references.iter().map(|r| {
                let address = r.address;
                div()
                    .id(SharedString::from(format!("address-ref-{address:x}")))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(6.))
                    .py(px(3.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgba(0xffffff0f)))
                    .font_family(theme::MONO_FONT)
                    .child(
                        div()
                            .w(px(70.))
                            .flex_none()
                            .font_family(theme::UI_FONT)
                            .text_size(px(11.5))
                            .text_color(theme::description_foreground())
                            .child(r.kind),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(c(0x4fc1ff))
                            .child(format!("{address:0digits$X}")),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(instruction_text(&r.text)),
                    )
                    .children(
                        r.function
                            .clone()
                            .map(|f| div().text_color(code_colors::current().label).child(f)),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.emit(AddressEvent::GoTo(address));
                        this.close(cx);
                    }))
            }))
            .into_any_element()
    }
}

/// An instruction as the listing colours it: its mnemonic, then its operands by register role.
fn instruction_text(text: &str) -> AnyElement {
    let palette = code_colors::current();
    let (mnemonic, operands) = text.split_once(' ').unwrap_or((text, ""));
    div()
        .flex()
        .whitespace_nowrap()
        .child(
            div()
                .text_color(palette.mnemonic)
                .child(format!("{mnemonic}\u{a0}")),
        )
        .children(
            operand_tokens(operands.trim())
                .into_iter()
                .map(|(t, colour, _): (String, Rgba, bool)| div().text_color(colour).child(t)),
        )
        .into_any_element()
}

fn note_text(text: String) -> AnyElement {
    div()
        .py(px(10.))
        .font_family(theme::UI_FONT)
        .text_size(px(12.5))
        .text_color(theme::description_foreground())
        .child(text)
        .into_any_element()
}

impl Render for AddressEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let digits = self.digits;
        let body = match self.tab {
            Tab::Edit => self.render_edit(cx),
            Tab::History => self.render_history(),
            Tab::References => self.render_references(cx),
        };
        let tab = |id: &'static str, label: &'static str, which: Tab, count: usize| {
            cd_tab(id, label, self.tab == which, count)
        };
        let refs_count = self
            .refs_state
            .as_ref()
            .filter(|s| s.done)
            .map(|s| s.matches.len())
            .unwrap_or(0);
        // The backdrop: a click on it closes, as Code Designer's.
        div()
            .id("address-editor-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .pt(px(60.))
            .bg(rgba(0x00000066))
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .child(
                div()
                    .id("address-editor")
                    .track_focus(&self.focus)
                    .w(px(620.))
                    .max_h(px(560.))
                    .flex()
                    .flex_col()
                    .bg(widget_bg())
                    .border_1()
                    .border_color(panel_border())
                    .rounded(px(4.))
                    .shadow_lg()
                    .font_family(theme::UI_FONT)
                    .text_size(px(13.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                        if e.keystroke.key == "escape" {
                            cx.stop_propagation();
                            this.close(cx);
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(12.))
                            .py(px(8.))
                            .border_b_1()
                            .border_color(panel_border())
                            .child(
                                div()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child("Address Editor"),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .font_family(theme::MONO_FONT)
                                    .text_color(c(0x4fc1ff))
                                    .child(format!("0x{:0digits$X}", self.address)),
                            )
                            .child(
                                crate::workbench::parts::action_button(
                                    "address-editor-close",
                                    icons::CLOSE,
                                )
                                .on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.close(cx)),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(4.))
                            .px(px(12.))
                            .py(px(6.))
                            .border_b_1()
                            .border_color(panel_border())
                            .child(tab("address-tab-edit", "Edit", Tab::Edit, 0).on_click(
                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.tab = Tab::Edit;
                                    cx.notify();
                                }),
                            ))
                            .child(
                                tab(
                                    "address-tab-history",
                                    "History",
                                    Tab::History,
                                    self.history.len(),
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| {
                                        this.tab = Tab::History;
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                tab(
                                    "address-tab-refs",
                                    "References",
                                    Tab::References,
                                    refs_count,
                                )
                                .on_click(cx.listener(
                                    |this, _: &ClickEvent, _, cx| this.show_references(cx),
                                )),
                            ),
                    )
                    .child(
                        div()
                            .id("address-editor-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(12.))
                            .py(px(10.))
                            .child(body),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_each_kind_of_reference() {
        assert_eq!(reference_kind("jal", Some(0x0c040000), 0x100000), "Call");
        assert_eq!(reference_kind("j", Some(0x08040000), 0x100000), "Jump");
        assert_eq!(reference_kind("lui", Some(0x3c020010), 0x100000), "Address");
        assert_eq!(reference_kind("sll", Some(0x00100000), 0x100000), "Pointer");
        assert_eq!(
            reference_kind("addiu", Some(0x24420000), 0x100000),
            "Reference"
        );
        assert_eq!(word_of(&[0x05, 0x00, 0x02, 0x24], false), Some(0x24020005));
        assert_eq!(word_of(&[0x24, 0x02, 0x00, 0x05], true), Some(0x24020005));
        assert_eq!(word_of(&[1, 2], false), None);
    }
}
