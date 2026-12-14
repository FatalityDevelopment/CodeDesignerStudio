//! The Disassembly editor (`web/src/contrib/console/disassemblyEditor.tsx`): a CPU's code as the emulator
//! disassembles it (Code.Disassemble), following the program counter when paused. The margin shows breakpoints
//! and the PC; click it (or F9) to toggle a breakpoint, click a branch target (or Enter) to go there, Back
//! returns; Ctrl+F10 runs to the selected line. The wheel and the keys scroll; scrolling up asks for the
//! instructions before the top line, so any ISA works.

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    App, AppContext, Bounds, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Pixels, Render,
    Rgba, ScrollEvent, SharedString, StatefulInteractiveElement, Styled, Subscription, Window,
    canvas,
    component::{
        Sizable,
        button::Button,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    div,
    prelude::FluentBuilder,
    px, rgb,
};

use super::{
    cdp::pb,
    target::{self, State},
};
use crate::{
    base::icons::{self, icon},
    theme,
    workbench::parts,
};

pub const DISASSEMBLY: &str = "console.disassembly";
const ROW: f32 = 20.;

/// A register name's colour by its MIPS role, as Code Designer's (`dis-reg-*` in the web build).
fn register_colour(name: &str) -> Option<Rgba> {
    let bare = name.trim_start_matches('$').to_ascii_lowercase();
    let role = match bare.as_str() {
        "zero" => 0x8b949e,
        "at" => 0xc586c0,
        "v0" | "v1" | "ra" => 0xff6b7a,
        "a0" | "a1" | "a2" | "a3" => 0x9cdcfe,
        "t0" | "t1" | "t2" | "t3" | "t4" | "t5" | "t6" | "t7" | "t8" | "t9" => 0xb5cea8,
        "s0" | "s1" | "s2" | "s3" | "s4" | "s5" | "s6" | "s7" | "s8" | "sp" | "fp" => 0xdcdcaa,
        "k0" | "k1" => 0xf48771,
        "gp" | "hi" | "lo" | "sa" | "acc" | "q" | "p" | "i" | "r" => 0x4ec9b0,
        _ if name.starts_with('$') => 0x4ec9b0,
        b if (b.starts_with('f') || b.starts_with("vf") || b.starts_with("vi"))
            && b.trim_start_matches(['f', 'v', 'i']).parse::<u32>().is_ok() =>
        {
            0x4ec9b0
        }
        _ => return None,
    };
    Some(rgb(role))
}

/// Operand text as coloured runs: registers by role, numbers, punctuation (`operandTokens`).
pub fn operand_tokens(operands: &str) -> Vec<(String, Rgba)> {
    let mut out: Vec<(String, Rgba)> = Vec::new();
    let chars: Vec<char> = operands.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c == '$' || c.is_ascii_alphabetic() || c == '_' {
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_alphanumeric() || chars[i] == '_' || chars[i] == '.')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let colour = register_colour(&word).unwrap_or(rgb(0xd4d4d4));
            out.push((word, colour));
        } else if c.is_ascii_digit()
            || (c == '-' && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit()))
        {
            i += 1;
            while i < chars.len()
                && (chars[i].is_ascii_hexdigit() || chars[i] == 'x' || chars[i] == 'X')
            {
                i += 1;
            }
            out.push((chars[start..i].iter().collect(), rgb(0xd7ba7d)));
        } else if ",()[]+".contains(c) {
            i += 1;
            out.push((c.to_string(), rgb(0x8b949e)));
        } else {
            i += 1;
            out.push((c.to_string(), rgb(0xd4d4d4)));
        }
    }
    out
}

/// An instruction's bytes as the word a listing shows (little-endian bytes, most significant first).
fn word_text(bytes: &[u8]) -> String {
    bytes.iter().rev().map(|b| format!("{b:02x}")).collect()
}

pub fn parse_address(text: &str) -> Option<u64> {
    let t = text.trim().replace('_', "");
    let t = t.trim_start_matches("0x").trim_start_matches("0X");
    (!t.is_empty() && t.len() <= 16)
        .then(|| u64::from_str_radix(t, 16).ok())
        .flatten()
}

pub struct Disassembly {
    focus: FocusHandle,
    goto: Entity<InputState>,
    cpu: Option<String>,
    /// The first line's address; None until the first load.
    top: Option<u64>,
    lines: Vec<pb::Instruction>,
    rows: usize,
    /// Follow the program counter on each pause.
    follow: bool,
    selected: Option<u64>,
    history: Vec<u64>,
    problem: Option<String>,
    /// Loads in flight: only the latest one's reply is shown (replies can arrive out of order).
    loads: u64,
    seen_pauses: u64,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    _subscription: Subscription,
}

impl Disassembly {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let goto = cx.new(|cx| InputState::new(window, cx).placeholder("Go to address…"));
        let subscription = cx.subscribe_in(
            &goto,
            window,
            |this, state, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    let text = state.read(cx).value().to_string();
                    if let Some(address) = parse_address(&text) {
                        this.go_to(address, cx);
                        this.focus.focus(window, cx);
                    } else {
                        this.problem = Some(format!("'{text}' is not a hex address."));
                        cx.notify();
                    }
                }
            },
        );
        Self {
            focus: cx.focus_handle(),
            goto,
            cpu: None,
            top: None,
            lines: Vec::new(),
            rows: 30,
            follow: true,
            selected: None,
            history: Vec::new(),
            problem: None,
            loads: 0,
            seen_pauses: u64::MAX,
            bounds: Rc::new(Cell::new(None)),
            _subscription: subscription,
        }
    }

    fn cpu(&self, cx: &App) -> Option<pb::Cpu> {
        let d = target::description(cx)?;
        self.cpu
            .as_ref()
            .and_then(|id| d.cpus.iter().find(|c| &c.id == id))
            .or(d.cpus.first())
            .cloned()
    }

    /// The selected CPU's program counter while paused.
    fn pc(&self, cx: &App) -> Option<u64> {
        let cpu = self.cpu(cx)?;
        target::console(cx)?
            .paused
            .as_ref()?
            .pcs
            .get(&cpu.id)
            .copied()
    }

    /// Loads the rows from `before` instructions above `address`.
    fn load(&mut self, address: u64, before: u32, cx: &mut Context<Self>) {
        let Some(cpu) = self.cpu(cx) else { return };
        self.loads += 1;
        let mine = self.loads;
        let weak = cx.entity().downgrade();
        let request = pb::DisassembleRequest {
            cpu: cpu.id.clone(),
            address: Some(pb::Address {
                space: cpu.code_space.clone(),
                address,
            }),
            count: self.rows as u32 + 2,
            before,
            hints: pb::HintLevel::Full as i32,
            ..Default::default()
        };
        target::call(
            cx,
            "Code.Disassemble",
            |c| async move { c.code_client().disassemble(request).await },
            move |reply, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if mine != this.loads {
                        return;
                    }
                    let at = reply
                        .instructions
                        .iter()
                        .position(|i| i.address >= address)
                        .unwrap_or(0);
                    let start = at.saturating_sub(before as usize);
                    this.lines = reply.instructions[start..].to_vec();
                    this.top = Some(this.lines.first().map(|i| i.address).unwrap_or(address));
                    this.problem = this
                        .lines
                        .is_empty()
                        .then(|| "Nothing can be read here.".to_owned());
                    cx.notify();
                });
            },
        );
    }

    /// Shows `address` (a third of the way down), remembering where Back returns to.
    fn go_to(&mut self, address: u64, cx: &mut Context<Self>) {
        if let Some(top) = self.top {
            self.history.push(top);
        }
        self.follow = false;
        self.selected = Some(address);
        self.load(address, (self.rows / 3) as u32, cx);
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(address) = self.history.pop() {
            self.follow = false;
            self.load(address, 0, cx);
        }
    }

    fn show_pc(&mut self, cx: &mut Context<Self>) {
        if let Some(pc) = self.pc(cx) {
            self.follow = true;
            self.selected = Some(pc);
            self.load(pc, (self.rows / 3) as u32, cx);
        }
    }

    /// Scrolls by `delta` lines (negative: up).
    fn scroll(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(top) = self.top else { return };
        if delta > 0 {
            let ix = (delta as usize).min(self.lines.len().saturating_sub(1));
            if let Some(line) = self.lines.get(ix) {
                self.load(line.address, 0, cx);
            }
        } else if delta < 0 {
            self.load(top, delta.unsigned_abs() as u32, cx);
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let selected_ix = self
            .selected
            .and_then(|a| self.lines.iter().position(|l| l.address == a));
        match (ks.key.as_str(), ks.modifiers.control, ks.modifiers.alt) {
            ("down", false, _) => match selected_ix {
                Some(ix) if ix + 1 < self.rows.min(self.lines.len()) => {
                    self.selected = Some(self.lines[ix + 1].address)
                }
                Some(_) => self.scroll(1, cx),
                None => self.selected = self.lines.first().map(|l| l.address),
            },
            ("up", false, _) => match selected_ix {
                Some(ix) if ix > 0 => self.selected = Some(self.lines[ix - 1].address),
                Some(_) => self.scroll(-1, cx),
                None => self.selected = self.lines.first().map(|l| l.address),
            },
            ("pagedown", _, _) => self.scroll(self.rows as isize - 1, cx),
            ("pageup", _, _) => self.scroll(-(self.rows as isize - 1), cx),
            ("f9", _, _) => {
                if let (Some(cpu), Some(address)) = (self.cpu(cx), self.selected) {
                    target::toggle_breakpoint(cpu.id, address, cx);
                }
            }
            ("f10", true, _) => {
                if let (Some(cpu), Some(address)) = (self.cpu(cx), self.selected) {
                    target::run_to(cpu.id, address, cx);
                }
            }
            ("enter", _, _) => {
                let target = selected_ix.and_then(|ix| self.lines[ix].target);
                if let Some(target) = target {
                    self.go_to(target, cx);
                }
            }
            ("left", _, true) | ("backspace", false, false) => self.back(cx),
            ("g", true, _) => {
                let goto = self.goto.clone();
                goto.update(cx, |s, cx| s.focus(window, cx));
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn on_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = f32::from(event.delta.pixel_delta(px(ROW)).y);
        let lines = -(delta / ROW).round() as isize;
        if lines != 0 {
            self.follow = false;
            self.scroll(lines, cx);
        }
    }

    fn toolbar(
        &mut self,
        cpus: &[pb::Cpu],
        current: &pb::Cpu,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let options: Vec<(String, String)> = cpus
            .iter()
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        let follow = self.follow;
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .py(px(4.))
            .border_b_1()
            .border_color(theme::widget_border())
            .text_size(px(12.))
            .child(
                Button::new("disasm-cpu")
                    .label(current.name.clone())
                    .dropdown_caret(true)
                    .outline()
                    .xsmall()
                    .bg(theme::dropdown_bg())
                    .border_color(theme::dropdown_border())
                    .rounded(px(2.))
                    .dropdown_menu(move |mut menu, _, _| {
                        for (id, name) in &options {
                            let weak = weak.clone();
                            let id = id.clone();
                            menu = menu.item(PopupMenuItem::new(name.clone()).on_click(
                                move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.cpu = Some(id.clone());
                                        this.top = None;
                                        this.lines.clear();
                                        this.history.clear();
                                        cx.notify();
                                    });
                                },
                            ));
                        }
                        menu
                    }),
            )
            .child(div().w(px(170.)).child(Input::new(&self.goto).xsmall()))
            .child(
                parts::action_button("disasm-back", icons::ARROW_LEFT)
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Back (Alt+Left)")
                            .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.back(cx))),
            )
            .child(
                parts::action_button("disasm-pc", icons::DEBUG_STACKFRAME)
                    .tooltip(|window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new("Go to the Program Counter")
                            .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.show_pc(cx))),
            )
            .child(
                parts::action_button(
                    "disasm-follow",
                    if follow {
                        icons::EYE
                    } else {
                        icons::EYE_CLOSED
                    },
                )
                .tooltip(move |window, cx| {
                    gpui_kit::component::tooltip::Tooltip::new(if follow {
                        "Following the PC on each pause"
                    } else {
                        "Not following the PC"
                    })
                    .build(window, cx)
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.follow = !this.follow;
                    if this.follow {
                        this.show_pc(cx);
                    }
                    cx.notify();
                })),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_color(theme::description_foreground())
                    .child(current.isa.clone()),
            )
    }
}

impl Focusable for Disassembly {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Disassembly {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = target::console(cx).is_some_and(|c| c.state == State::Connected);
        let Some(d) = target::description(cx).filter(|_| connected).cloned() else {
            return message("No emulator is connected. Start one from Run and Debug.");
        };
        let Some(cpu) = self.cpu(cx) else {
            return message("This emulator describes no CPU.");
        };

        // Fit the rows to the height drawn last frame.
        if let Some(b) = self.bounds.get() {
            let rows = ((f32::from(b.size.height) / ROW).floor() as usize).max(1);
            if rows != self.rows {
                self.rows = rows;
                if let Some(top) = self.top {
                    self.load(top, 0, cx);
                }
            }
        }
        // Each pause: follow the PC (when it left the rows shown); first show: the PC, else where code starts.
        let pauses = target::console(cx).map(|c| c.pauses).unwrap_or(0);
        let pc = self.pc(cx);
        if pauses != self.seen_pauses {
            self.seen_pauses = pauses;
            if let Some(pc) = pc
                && (self.follow || self.top.is_none())
            {
                self.selected = Some(pc);
                let shown = self
                    .lines
                    .iter()
                    .take(self.rows.saturating_sub(2))
                    .any(|l| l.address == pc);
                if !shown {
                    self.load(pc, (self.rows / 3) as u32, cx);
                }
            }
        }
        if self.top.is_none() && self.loads == 0 {
            let start = pc.unwrap_or_else(|| {
                // No PC yet (running): where code starts on the EE (0x00100000), else the code space's base.
                d.spaces
                    .iter()
                    .find(|s| s.id == cpu.code_space)
                    .map(|s| {
                        if s.base <= 0x10_0000 && s.base + s.size > 0x10_0000 {
                            0x10_0000
                        } else {
                            s.base
                        }
                    })
                    .unwrap_or(0)
            });
            self.load(start, 0, cx);
        }

        let breakpoints: Vec<(u64, bool)> = target::console(cx)
            .map(|c| {
                c.breakpoints
                    .iter()
                    .filter(|b| b.cpu == cpu.id && b.kind == pb::BreakpointKind::Execute as i32)
                    .filter_map(|b| Some((b.address.as_ref()?.address, b.enabled)))
                    .collect()
            })
            .unwrap_or_default();
        let cpu_id = cpu.id.clone();
        let rows = self
            .lines
            .iter()
            .take(self.rows)
            .cloned()
            .collect::<Vec<_>>();
        let selected = self.selected;
        let listing = rows.into_iter().map(|line| {
            let address = line.address;
            let is_pc = pc == Some(address);
            let bp = breakpoints
                .iter()
                .find(|(a, _)| *a == address)
                .map(|(_, enabled)| *enabled);
            let target_address = line.target;
            let cpu_for_bp = cpu_id.clone();
            div()
                .id(SharedString::from(format!("dis-{address:x}")))
                .h(px(ROW))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .when(is_pc, |d| d.bg(gpui_kit::rgba(0xffff0026)))
                .when(!is_pc && selected == Some(address), |d| {
                    d.bg(theme::list_inactive_selection())
                })
                .hover(|s| s.bg(theme::list_hover()))
                .child(
                    // The margin: breakpoint dot, PC arrow; a click toggles a breakpoint.
                    div()
                        .id(SharedString::from(format!("dis-margin-{address:x}")))
                        .w(px(22.))
                        .h_full()
                        .flex_none()
                        .relative()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when_some(bp, |d, enabled| {
                            d.child(div().size(px(10.)).rounded_full().bg(if enabled {
                                rgb(0xe05555)
                            } else {
                                rgb(0x848484)
                            }))
                        })
                        .when(is_pc, |d| {
                            d.child(
                                icon(icons::DEBUG_STACKFRAME, px(16.))
                                    .absolute()
                                    .text_color(rgb(0xffcc00)),
                            )
                        })
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            target::toggle_breakpoint(cpu_for_bp.clone(), address, cx);
                        }),
                )
                .child(
                    div()
                        .w(px(76.))
                        .flex_none()
                        .text_color(rgb(0x6e7681))
                        .child(format!("{address:08x}")),
                )
                .child(
                    div()
                        .w(px(76.))
                        .flex_none()
                        .text_color(rgb(0x8b949e))
                        .child(word_text(&line.bytes)),
                )
                .child(
                    div()
                        .w(px(72.))
                        .flex_none()
                        .text_color(rgb(0x569cd6))
                        .child(line.mnemonic.clone()),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("dis-ops-{address:x}")))
                        .w(px(220.))
                        .flex_none()
                        .flex()
                        .overflow_hidden()
                        .children(
                            operand_tokens(&line.operands)
                                .into_iter()
                                .map(|(t, c)| div().text_color(c).child(t.replace(' ', "\u{a0}"))),
                        )
                        .when_some(target_address, |d, to| {
                            d.cursor_pointer().on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.go_to(to, cx);
                                },
                            ))
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .text_color(rgb(0x6a9955))
                        .child(if line.hint.is_empty() {
                            String::new()
                        } else {
                            format!("; {}", line.hint)
                        }),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.selected = Some(address);
                    this.focus.focus(window, cx);
                    cx.notify();
                }))
        });
        let listing: Vec<_> = listing.collect();

        let bounds = self.bounds.clone();
        let cpus = d.cpus.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(theme::MONO_FONT)
            .text_size(px(13.))
            .child(self.toolbar(&cpus, &cpu, cx))
            .when_some(self.problem.clone(), |d, p| {
                d.child(
                    div()
                        .px(px(12.))
                        .py(px(4.))
                        .text_color(rgb(0xf48771))
                        .font_family(theme::UI_FONT)
                        .text_size(px(12.))
                        .child(p),
                )
            })
            .child(
                div()
                    .id("disasm-lines")
                    .key_context("Disassembly")
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .on_scroll(cx.listener(Self::on_scroll))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
                    )
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(
                        canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                            .absolute()
                            .size_full(),
                    )
                    .children(listing),
            )
            .into_any_element()
    }
}

fn message(text: &'static str) -> gpui_kit::AnyElement {
    div()
        .p(px(20.))
        .text_color(theme::description_foreground())
        .child(text)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_operands_by_register_role() {
        let tokens = operand_tokens("sp, 0x10(ra)");
        let texts: Vec<&str> = tokens.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(texts, ["sp", ",", " ", "0x10", "(", "ra", ")"]);
        assert_eq!(tokens[0].1, rgb(0xdcdcaa));
        assert_eq!(tokens[3].1, rgb(0xd7ba7d));
        assert_eq!(tokens[5].1, rgb(0xff6b7a));
    }

    #[test]
    fn parses_addresses() {
        assert_eq!(parse_address("0x00100000"), Some(0x100000));
        assert_eq!(parse_address(" 8000_0000 "), Some(0x8000_0000));
        assert_eq!(parse_address("zz"), None);
        assert_eq!(word_text(&[0x08, 0x00, 0xe0, 0x03]), "03e00008");
    }
}
