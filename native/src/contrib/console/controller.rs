//! The virtual controller (`web/src/contrib/console/controllerEditor.tsx`), as Code Designer's: the console's
//! controller picture, live. Clicking a button presses it in the game (Shift-click holds it), the sticks drag, and
//! the keys bound in Console Setup work while it has the focus. It lights up whatever is sent (keyboard, gamepad or
//! clicks) and, once the game's pad word is known, what the game reads (orange). Beside it, the Joker builder: a
//! button combination, the pad word's address (found live), and the activator code around the codes to gate. The
//! Joker panel collapses (the toolbar's panel button, or F11 with the controller focused).

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, AppContext, AsyncApp, Bounds, ClickEvent, ClipboardItem, Context, Entity,
    FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, WeakEntity, Window,
    canvas,
    component::{
        Sizable,
        button::Button,
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div, img,
    prelude::FluentBuilder,
    px, rgb, rgba,
};
use serde_json::{Value, json};

use super::{
    cdp::{self, Cdp, pb},
    input_map::{bindings_for, control_values, is_axis, key_code},
    input_mix,
    joker::{self, Candidate, Encoding},
    setup::{Art, Shape, art_for},
    target::{self, State},
};
use crate::{
    base::{
        icons::{self, Glyph, icon},
        storage,
    },
    theme,
    workbench::parts,
};

pub const CONTROLLER: &str = "console.controller";
const SAVED: &str = "controller.joker";
/// A momentary click holds the button this long, so the game sees it for a few frames.
const TAP: Duration = Duration::from_millis(120);
/// How often the game's pad word is read (and a capture checked).
const POLL: Duration = Duration::from_millis(100);
const GAME_GLOW: u32 = 0xffb454;

/// Each button's glow, as its own colour.
fn glow(id: &str) -> u32 {
    match id {
        "triangle" => 0x4ec9b0,
        "circle" => 0xf48771,
        "cross" => 0x569cd6,
        "square" => 0xc586c0,
        "l1" | "l2" | "r1" | "r2" => 0x569cd6,
        "up" | "down" | "left" | "right" => 0xdcdcaa,
        _ => 0x9cdcfe,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Play,
    Build,
}

/// What the mouse is holding on the picture.
enum Pointer {
    /// A button pressed by a click (let go a moment after the mouse is).
    Button(String),
    /// A stick: which one (its x axis), where the press began, and whether it has moved.
    Stick {
        x: String,
        start: Point<Pixels>,
        dragged: bool,
    },
}

pub struct Controller {
    focus: FocusHandle,
    port: Option<String>,
    mode: Mode,
    combo: Vec<String>,
    /// The console the controller shows ("ps2", "nds"), whose combination `combo` is.
    system: String,
    /// Each other console's combination, kept while another is shown.
    combos: HashMap<String, Vec<String>>,
    address: Entity<InputState>,
    high: bool,
    swap: bool,
    body: Entity<TextareaState>,
    each: bool,
    collapsed: bool,
    found: Vec<Candidate>,
    finding: bool,
    /// While capturing: the largest combination held so far.
    capturing: Option<Vec<String>>,
    game_word: Option<u16>,
    message: Option<String>,
    /// An address chosen from the candidates, for the field (set on the next render).
    pending_address: Option<String>,
    held: HashSet<String>,
    keys: HashSet<String>,
    sticks: HashMap<String, (f32, f32)>,
    pointer: Option<Pointer>,
    art: Option<((String, String), Option<Art>)>,
    /// Where the picture is drawn, and the area it is fitted into.
    stage: Rc<Cell<Option<Bounds<Pixels>>>>,
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    _poll: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Controller {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let saved = storage::get(SAVED).unwrap_or(Value::Null);
        let text = |k: &str| saved[k].as_str().unwrap_or("").to_owned();
        let address = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Address")
                .default_value(text("address"))
        });
        let body = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx)
                .auto_grow(3, 10)
                .placeholder("20123456 000003E8\n(none: just the activator line)");
            state.set_value(text("body"), window, cx);
            state
        });
        let subscriptions = vec![
            cx.subscribe(&address, |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    this.game_word = None;
                    this.save(cx);
                    cx.notify();
                }
            }),
            cx.subscribe(&body, |this, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) {
                    this.save(cx);
                    cx.notify();
                }
            }),
        ];
        let poll = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(POLL).await;
                let Ok(wanted) = this.update(cx, |this, cx| {
                    this.check_capture(cx);
                    this.pad_address(cx).zip(target::connection(cx))
                }) else {
                    break;
                };
                let word = match wanted {
                    Some((address, cdp)) => read_word(cdp, address).await,
                    None => None,
                };
                if this
                    .update(cx, |this, cx| {
                        if this.game_word != word {
                            this.game_word = word;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        cx.on_release(|this: &mut Self, cx| {
            // Closing the tab lets go of everything it held.
            if let Some(port) = &this.port {
                input_mix::send(cx, port, HashMap::new(), input_mix::Source::Virtual);
            }
        })
        .detach();
        let combo = saved["combo"]
            .as_array()
            .map(|a| joker::sort_combo(a.iter().filter_map(Value::as_str)))
            .unwrap_or_default();
        let combos: HashMap<String, Vec<String>> = saved["combos"]
            .as_object()
            .map(|o| {
                o.iter()
                    .map(|(k, v)| {
                        let list = v
                            .as_array()
                            .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>());
                        (k.clone(), joker::sort_combo(list.unwrap_or_default()))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let system = saved["system"].as_str().unwrap_or("ps2").to_owned();
        Self {
            focus: cx.focus_handle(),
            port: None,
            mode: if saved["mode"] == "build" {
                Mode::Build
            } else {
                Mode::Play
            },
            combo,
            system,
            combos,
            address,
            high: saved["polarity"] == "high",
            swap: saved["swap"].as_bool().unwrap_or(false),
            body,
            each: saved["each"].as_bool().unwrap_or(false),
            collapsed: saved["collapsed"].as_bool().unwrap_or(false),
            found: Vec::new(),
            finding: false,
            capturing: None,
            game_word: None,
            message: None,
            pending_address: None,
            held: HashSet::new(),
            keys: HashSet::new(),
            sticks: HashMap::new(),
            pointer: None,
            art: None,
            stage: Rc::new(Cell::new(None)),
            area: Rc::new(Cell::new(None)),
            _poll: poll,
            _subscriptions: subscriptions,
        }
    }

    fn save(&self, cx: &App) {
        let mut combos = self.combos.clone();
        combos.insert(self.system.clone(), self.combo.clone());
        storage::set(
            SAVED,
            json!({
                "mode": if self.mode == Mode::Build { "build" } else { "play" },
                "combo": self.combo,
                "system": self.system,
                "combos": combos,
                "address": self.address.read(cx).value().to_string(),
                "polarity": if self.high { "high" } else { "low" },
                "swap": self.swap,
                "body": self.body.read(cx).value().to_string(),
                "each": self.each,
                "collapsed": self.collapsed,
            }),
        );
    }

    fn enc(&self) -> Encoding {
        Encoding {
            high: self.high,
            swap: self.swap,
        }
    }

    /// The pad word's address in EE RAM, when one is typed.
    /// The PS2 pad word's address, typed or found (the DS's key registers are fixed: no word to find).
    fn pad_address(&self, cx: &App) -> Option<u32> {
        if self.system != "ps2" {
            return None;
        }
        let text = self.address.read(cx).value().trim().to_lowercase();
        let digits = text.strip_prefix("0x").unwrap_or(&text);
        if digits.is_empty() || digits.len() > 8 {
            return None;
        }
        u32::from_str_radix(digits, 16)
            .ok()
            .map(|a| a & joker::EE_MASK)
    }

    /// The port shown, and its device (the first port until one is picked).
    fn port_and_device(&self, cx: &App) -> Option<(pb::InputPort, pb::InputDevice)> {
        let d = target::description(cx)?;
        let port = self
            .port
            .as_ref()
            .and_then(|id| d.input_ports.iter().find(|p| &p.id == id))
            .or(d.input_ports.first())?
            .clone();
        let device = port
            .devices
            .iter()
            .find(|x| x.id == port.current_device)?
            .clone();
        Some((port, device))
    }

    /// Sends what the picture holds: clicked buttons, held keys and stick positions.
    fn push(&mut self, cx: &mut Context<Self>) {
        let Some((port, device)) = self.port_and_device(cx) else {
            return;
        };
        if !target::is_connected(cx) {
            return;
        }
        let system = target::description(cx)
            .and_then(|d| d.system.as_ref())
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let bindings = bindings_for(cx, &system, &port, &device);
        let keyed = control_values(&device, &bindings, &self.keys, None);
        let mut values = HashMap::new();
        for c in &device.controls {
            if is_axis(c) {
                continue;
            }
            if self.held.contains(&c.id) || keyed.get(&c.id).copied().unwrap_or(0.) > 0. {
                values.insert(c.id.clone(), if c.max > 0. { c.max } else { 1. });
            }
        }
        let art = self.art.as_ref().and_then(|(_, a)| a.clone());
        for stick in art.iter().flat_map(|a| a.sticks.iter()) {
            let control = |id: &str| device.controls.iter().find(|c| c.id == id);
            let centre = |c: &pb::InputControl| (c.min + c.max) / 2.;
            if let Some((ox, oy)) = self.sticks.get(&stick.x) {
                for (id, v) in [(&stick.x, *ox), (&stick.y, *oy)] {
                    if let Some(c) = control(id) {
                        values.insert(
                            id.clone(),
                            (centre(c) + f64::from(v) * (c.max - c.min) / 2.).round(),
                        );
                    }
                }
            } else if [&stick.x, &stick.y].iter().any(|id| {
                control(id).is_some_and(|c| keyed.get(*id).is_some_and(|v| *v != centre(c)))
            }) {
                for id in [&stick.x, &stick.y] {
                    if let Some(v) = keyed.get(id) {
                        values.insert(id.clone(), *v);
                    }
                }
            }
        }
        input_mix::send(cx, &port.id, values, input_mix::Source::Virtual);
        cx.notify();
    }

    fn release_all(&mut self, cx: &mut Context<Self>) {
        self.held.clear();
        self.keys.clear();
        self.sticks.clear();
        self.push(cx);
    }

    /// Lets go of `id` a moment from now, so a click is seen for a few frames.
    fn release_later(&mut self, id: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            cx.background_executor().timer(TAP).await;
            let _ = this.update(cx, |this, cx| {
                this.held.remove(&id);
                this.push(cx);
            });
        })
        .detach();
    }

    fn tap(&mut self, id: String, cx: &mut Context<Self>) {
        self.held.insert(id.clone());
        self.push(cx);
        self.release_later(id, cx);
    }

    fn toggle_combo(&mut self, id: &str, cx: &mut Context<Self>) {
        if !joker::is_combo_button(&self.system, id) {
            return;
        }
        let mut combo: Vec<String> = self.combo.clone();
        if let Some(i) = combo.iter().position(|b| b == id) {
            combo.remove(i);
        } else {
            combo.push(id.to_owned());
        }
        self.combo = joker::sort_combo(combo.iter().map(String::as_str));
        self.save(cx);
        cx.notify();
    }

    fn on_button(
        &mut self,
        id: String,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        self.focus.focus(window, cx);
        if self.mode == Mode::Build {
            self.toggle_combo(&id, cx);
            return;
        }
        if e.modifiers.shift {
            if !self.held.remove(&id) {
                self.held.insert(id);
            }
            self.push(cx);
            return;
        }
        self.held.insert(id.clone());
        self.pointer = Some(Pointer::Button(id));
        self.push(cx);
    }

    fn on_mouse_move(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(Pointer::Stick { x, start, dragged }) = &mut self.pointer else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let moved = f32::from(e.position.x - start.x).hypot(f32::from(e.position.y - start.y));
        if !*dragged && moved < 6. {
            return;
        }
        *dragged = true;
        let x = x.clone();
        let (Some(stage), Some(art)) = (
            self.stage.get(),
            self.art.as_ref().and_then(|(_, a)| a.clone()),
        ) else {
            return;
        };
        let Some(stick) = art.sticks.iter().find(|s| s.x == x) else {
            return;
        };
        let width = f32::from(stage.size.width);
        let height = width * art.height / art.width;
        let centre_x = f32::from(stage.origin.x) + stick.at.0 / 100. * width;
        let centre_y = f32::from(stage.origin.y) + stick.at.1 / 100. * height;
        let travel = (stick.travel / 100. * width).max(1.);
        let mut ox = (f32::from(e.position.x) - centre_x) / travel;
        let mut oy = (f32::from(e.position.y) - centre_y) / travel;
        let len = (ox * ox + oy * oy).sqrt();
        if len > 1. {
            ox /= len;
            oy /= len;
        }
        self.sticks.insert(x, (ox, oy));
        self.push(cx);
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        match self.pointer.take() {
            Some(Pointer::Button(id)) => self.release_later(id, cx),
            Some(Pointer::Stick { x, dragged, .. }) => {
                if dragged {
                    self.sticks.remove(&x);
                    self.push(cx);
                } else if let Some(press) = self
                    .art
                    .as_ref()
                    .and_then(|(_, a)| a.as_ref())
                    .and_then(|a| a.sticks.iter().find(|s| s.x == x))
                    .and_then(|s| s.press.clone())
                {
                    if self.mode == Mode::Build {
                        self.toggle_combo(&press, cx);
                    } else {
                        self.tap(press, cx);
                    }
                }
            }
            None => {}
        }
    }

    /// The keys bound in Console Setup, while the controller itself has the focus (not its fields).
    fn on_key(
        &mut self,
        key: &str,
        down: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.focus.is_focused(window) {
            return false;
        }
        if key == "f11" {
            if down {
                self.collapsed = !self.collapsed;
                self.save(cx);
                cx.notify();
            }
            return true;
        }
        let Some((port, device)) = self.port_and_device(cx) else {
            return false;
        };
        let system = target::description(cx)
            .and_then(|d| d.system.as_ref())
            .map(|s| s.id.clone())
            .unwrap_or_default();
        let Some(code) = key_code(key) else {
            return false;
        };
        if !bindings_for(cx, &system, &port, &device)
            .keyboard
            .contains_key(&code)
        {
            return false;
        }
        let changed = if down {
            self.keys.insert(code)
        } else {
            self.keys.remove(&code)
        };
        if changed {
            self.push(cx);
        }
        true
    }

    /// While capturing: the largest combination held, kept once everything is let go.
    fn check_capture(&mut self, cx: &mut Context<Self>) {
        let Some(best) = &self.capturing else { return };
        let Some((port, _)) = self.port_and_device(cx) else {
            return;
        };
        let live = input_mix::sent(cx, &port.id);
        let pressed = joker::sort_combo(
            live.iter()
                .filter(|(id, v)| **v > 0. && joker::is_combo_button(&self.system, id))
                .map(|(id, _)| id.as_str()),
        );
        if pressed.len() > best.len() {
            self.capturing = Some(pressed);
            cx.notify();
        } else if pressed.is_empty() && !best.is_empty() {
            self.combo = best.clone();
            self.capturing = None;
            self.save(cx);
            cx.notify();
        }
    }

    /// Holds the combination for a moment and compares EE RAM before and while it is held; keeps the halfwords that
    /// went from "nothing pressed" to the combination and back.
    fn find_live(&mut self, cx: &mut Context<Self>) {
        let Some(cdp) = target::connection(cx) else {
            return;
        };
        if self.combo.len() < 2 {
            self.message = Some(
                "Pick a combination of two or more buttons first: one button matches too much."
                    .into(),
            );
            cx.notify();
            return;
        }
        self.finding = true;
        self.message = None;
        self.held.clear();
        self.push(cx);
        let combo = self.combo.clone();
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let executor = cx.background_executor().clone();
            let wait = |ms: u64| executor.timer(Duration::from_millis(ms));
            wait(250).await;
            let idle = take_snapshot(cdp.clone(), "joker: idle").await;
            let _ = this.update(cx, |this, cx| {
                this.held.extend(combo.iter().cloned());
                this.push(cx);
            });
            wait(350).await;
            let during = take_snapshot(cdp.clone(), "joker: held").await;
            let _ = this.update(cx, |this, cx| {
                this.held.clear();
                this.push(cx);
            });
            let result = match (&idle, &during) {
                (Ok(a), Ok(b)) => diff(cdp.clone(), a.clone(), b.clone()).await,
                (Err(e), _) | (_, Err(e)) => Err(e.clone()),
            };
            wait(350).await;
            let result = match result {
                Ok(changes) => {
                    let candidates = joker::pad_candidates(&changes, &combo);
                    released(cdp.clone(), candidates).await
                }
                Err(e) => Err(e),
            };
            for id in [idle, during].into_iter().flatten() {
                drop_snapshot(cdp.clone(), id).await;
            }
            let _ = this.update(cx, |this, cx| {
                this.finding = false;
                match result {
                    Ok(found) if !found.is_empty() => {
                        let first = found[0].clone();
                        this.message = Some(format!(
                            "Found {} place{} the game keeps the pad word; using {:08X}.",
                            found.len(),
                            if found.len() == 1 { "" } else { "s" },
                            first.address
                        ));
                        this.found = found;
                        this.choose(&first, cx);
                    }
                    Ok(_) => {
                        this.found.clear();
                        this.message = Some(
                            "No pad word found: is the game reading the controller (not paused, not loading)? Try again in a menu or in play."
                                .into(),
                        );
                    }
                    Err(e) => this.message = Some(format!("Finding the pad word: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn choose(&mut self, c: &Candidate, cx: &mut Context<Self>) {
        let text = format!("{:08X}", c.address);
        self.high = c.enc.high;
        self.swap = c.enc.swap;
        // Setting a field's text needs the window: the next render does it.
        self.pending_address = Some(text);
        self.save(cx);
        cx.notify();
    }
}

// ── The target calls Find live makes ─────────────────────────────────────────

async fn read_word(cdp: Cdp, address: u32) -> Option<u16> {
    let request = pb::ReadMemoryRequest {
        range: Some(pb::AddressRange {
            space: "ee-ram".into(),
            address: u64::from(address),
            length: 2,
        }),
        peek: true,
    };
    let reply = cdp::run(async move { cdp.memory_client().read(request).await })
        .await
        .ok()?
        .ok()?
        .into_inner();
    (reply.data.len() == 2 && reply.unreadable.is_empty())
        .then(|| u16::from_le_bytes([reply.data[0], reply.data[1]]))
}

fn ee_ram() -> pb::AddressRange {
    pb::AddressRange {
        space: "ee-ram".into(),
        address: 0,
        length: 0x200_0000,
    }
}

async fn take_snapshot(cdp: Cdp, name: &str) -> Result<String, String> {
    let request = pb::TakeSnapshotRequest {
        ranges: vec![ee_ram()],
        name: name.into(),
    };
    match cdp::run(async move { cdp.snapshots_client().take(request).await }).await? {
        Ok(r) => Ok(r.into_inner().id),
        Err(s) => Err(cdp::describe(&s)),
    }
}

async fn diff(cdp: Cdp, from: String, to: String) -> Result<Vec<(u64, Vec<u8>, Vec<u8>)>, String> {
    let request = pb::DiffSnapshotsRequest {
        from,
        to,
        limit: 200_000,
    };
    match cdp::run(async move { cdp.snapshots_client().diff(request).await }).await? {
        Ok(r) => Ok(r
            .into_inner()
            .changes
            .into_iter()
            .map(|c| (c.range.map(|r| r.address).unwrap_or(0), c.before, c.after))
            .collect()),
        Err(s) => Err(cdp::describe(&s)),
    }
}

/// The candidates that read "nothing pressed" again once the combination is let go.
async fn released(cdp: Cdp, candidates: Vec<Candidate>) -> Result<Vec<Candidate>, String> {
    if candidates.is_empty() {
        return Ok(candidates);
    }
    let request = pb::ReadManyRequest {
        ranges: candidates
            .iter()
            .map(|c| pb::AddressRange {
                space: "ee-ram".into(),
                address: u64::from(c.address),
                length: 2,
            })
            .collect(),
        peek: true,
    };
    let reply = match cdp::run(async move { cdp.memory_client().read_many(request).await }).await? {
        Ok(r) => r.into_inner(),
        Err(s) => return Err(cdp::describe(&s)),
    };
    Ok(candidates
        .into_iter()
        .zip(reply.results)
        .filter(|(c, r)| {
            r.data.len() == 2
                && u16::from_le_bytes([r.data[0], r.data[1]]) == joker::pad_value(&[], c.enc)
        })
        .map(|(c, _)| c)
        .collect())
}

async fn drop_snapshot(cdp: Cdp, id: String) {
    let _ = cdp::run(async move {
        cdp.snapshots_client()
            .drop(pb::DropSnapshotRequest { id })
            .await
    })
    .await;
}

// ── Drawing ──────────────────────────────────────────────────────────────────

fn section(title: &'static str) -> impl IntoElement {
    div()
        .pt(px(6.))
        .text_size(px(11.))
        .font_weight(gpui_kit::FontWeight::BOLD)
        .text_color(theme::description_foreground())
        .child(title.to_uppercase())
}

fn checkbox(
    id: &'static str,
    checked: bool,
    label: &'static str,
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
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .bg(theme::input_bg())
                .border_1()
                .border_color(theme::input_border())
                .when(checked, |d| d.child(icon(icons::CHECK, px(14.)))),
        )
        .child(label)
}

fn tool(
    id: &'static str,
    glyph: Option<Glyph>,
    label: &str,
    active: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(4.))
        .h(px(24.))
        .px(px(8.))
        .rounded(px(4.))
        .cursor_pointer()
        .when(active, |d| d.bg(rgb(0x0e639c)).text_color(rgb(0xffffff)))
        .when(!active, |d| {
            d.bg(theme::input_bg())
                .hover(|s| s.bg(theme::toolbar_hover()))
        })
        .when_some(glyph, |d, g| d.child(icon(g, px(14.))))
        .when(!label.is_empty(), |d| d.child(label.to_owned()))
}

/// A colour with an alpha byte.
fn tint(colour: u32, alpha: u32) -> gpui_kit::Rgba {
    rgba((colour << 8) | alpha)
}

impl Focusable for Controller {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Controller {
    fn toolbar(
        &self,
        d: &pb::TargetDescription,
        port: &pb::InputPort,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let build = self.mode == Mode::Build && joker::has_joker(&self.system);
        let weak = cx.entity().downgrade();
        let ports: Vec<(String, String)> = d
            .input_ports
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        let port_menu = Button::new("controller-port")
            .label(port.name.clone())
            .dropdown_caret(true)
            .outline()
            .xsmall()
            .bg(theme::dropdown_bg())
            .border_color(theme::dropdown_border())
            .rounded(px(2.))
            .dropdown_menu(move |mut menu, _, _| {
                for (id, name) in &ports {
                    let (weak, id) = (weak.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(name.clone()).on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.release_all(cx);
                            this.port = Some(id.clone());
                            cx.notify();
                        });
                    }));
                }
                menu
            });
        let collapsed = self.collapsed;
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
            .child(port_menu)
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .child(
                        tool("controller-play", Some(icons::DEBUG_START), "Play", !build)
                            .tooltip(|w, cx| Tooltip::new("Clicks press buttons in the game").build(w, cx))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.mode = Mode::Play;
                                this.save(cx);
                                cx.notify();
                            })),
                    )
                    .when(joker::has_joker(&self.system), |d| d.child(
                        tool("controller-build", Some(icons::TOOLS), "Build Joker", build)
                            .tooltip(|w, cx| Tooltip::new("Clicks pick the Joker combination").build(w, cx))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.mode = Mode::Build;
                                this.save(cx);
                                cx.notify();
                            })),
                    )),
            )
            .child(div().flex_1())
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_color(theme::description_foreground())
                    .child(if build {
                        "Click buttons to add them to the combination."
                    } else {
                        "Click to press, Shift-click to hold, drag the sticks; your keys work while this has the focus."
                    }),
            )
            .child(
                parts::action_button(
                    "controller-panel",
                    if collapsed {
                        icons::LAYOUT_SIDEBAR_RIGHT_OFF
                    } else {
                        icons::LAYOUT_SIDEBAR_RIGHT
                    },
                )
                .tooltip(move |w, cx| {
                    Tooltip::new(if collapsed {
                        "Show the Joker panel (F11)"
                    } else {
                        "Hide the Joker panel: only the controller (F11)"
                    })
                    .build(w, cx)
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.collapsed = !this.collapsed;
                    this.save(cx);
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    /// The picture with its buttons and sticks lit for what is sent, what the game reads and the combination.
    fn stage(
        &self,
        art: &Art,
        device: &pb::InputDevice,
        live: &HashMap<String, f64>,
        game: &[String],
        pad_known: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let build = self.mode == Mode::Build && joker::has_joker(&self.system);
        let width = self
            .area
            .get()
            .map(|b| {
                let (w, h) = (
                    f32::from(b.size.width) - 32.,
                    f32::from(b.size.height) - 60.,
                );
                w.min(h * art.width / art.height).min(820.)
            })
            .unwrap_or(560.)
            .max(200.);
        let scale = width / art.width;
        let height = art.height * scale;
        let control = |id: &str| device.controls.iter().find(|c| c.id == id);
        let stage_bounds = self.stage.clone();
        let mut picture = div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .child(
                img(art.image.clone())
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(width))
                    .h(px(height)),
            )
            .child(
                canvas(move |b, _, _| stage_bounds.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            );
        for (id, x, y) in &art.buttons {
            if control(id).is_none() {
                continue;
            }
            let (left, top, w, h, round) = match art.shape(id, *x, *y) {
                Shape::Circle {
                    cx: c_x,
                    cy: c_y,
                    r,
                } => (
                    (c_x - r) * scale,
                    (c_y - r) * scale,
                    2. * r * scale,
                    2. * r * scale,
                    true,
                ),
                Shape::Rect { x, y, w, h } => (x * scale, y * scale, w * scale, h * scale, false),
            };
            let sent = live.get(id).copied().unwrap_or(0.) > 0.;
            let reads = game.contains(id);
            let picked = build && self.combo.contains(id);
            let tip: SharedString = joker::label(id).to_owned().into();
            let id_ = id.clone();
            picture = picture.child(
                div()
                    .id(SharedString::from(format!("controller-{id}")))
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px(w))
                    .h(px(h))
                    .map(|d| {
                        if round {
                            d.rounded_full()
                        } else {
                            d.rounded(px(10. * scale))
                        }
                    })
                    .cursor_pointer()
                    .border_2()
                    .border_color(if reads {
                        rgba((GAME_GLOW << 8) | 0xff)
                    } else if picked {
                        rgba(0xffffffff)
                    } else {
                        rgba(0x00000000)
                    })
                    .when(sent, |d| d.bg(tint(glow(id), 0x8c)))
                    .hover(|s| s.border_color(rgba(0xffffff80)))
                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                            this.on_button(id_.clone(), e, window, cx)
                        }),
                    ),
            );
        }
        for stick in &art.sticks {
            let (Some(cx_), Some(cy_)) = (control(&stick.x), control(&stick.y)) else {
                continue;
            };
            let axis = |c: &pb::InputControl| {
                let centre = (c.min + c.max) / 2.;
                let half = ((c.max - c.min) / 2.).max(1.);
                let v = live.get(&c.id).copied().unwrap_or(centre);
                ((v - centre) / half).clamp(-1., 1.) as f32
            };
            let travel = stick.travel / 100. * width;
            let cap = stick.cap / 100. * width;
            let hit = stick.radius / 100. * width;
            let (centre_x, centre_y) = (stick.at.0 / 100. * width, stick.at.1 / 100. * height);
            let (dx, dy) = (axis(cx_) * travel, axis(cy_) * travel);
            let pressed = stick
                .press
                .as_ref()
                .is_some_and(|p| live.get(p).copied().unwrap_or(0.) > 0.);
            let reads = stick.press.as_ref().is_some_and(|p| game.contains(p));
            let picked = build && stick.press.as_ref().is_some_and(|p| self.combo.contains(p));
            let moved = dx.abs() + dy.abs() > 1.;
            let tip: SharedString = match &stick.press {
                Some(p) => format!("{}: drag to move, click to press", joker::label(p)),
                None => "Drag to move".into(),
            }
            .into();
            let x_axis = stick.x.clone();
            picture = picture
                .when(moved || pressed, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(centre_x + dx - cap))
                            .top(px(centre_y + dy - cap))
                            .size(px(cap * 2.))
                            .rounded_full()
                            .border_2()
                            .border_color(rgb(0xc586c0))
                            .bg(tint(0xc586c0, if pressed { 0x80 } else { 0x40 })),
                    )
                })
                .when(reads || picked, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(centre_x - cap - 4.))
                            .top(px(centre_y - cap - 4.))
                            .size(px(cap * 2. + 8.))
                            .rounded_full()
                            .border_2()
                            .border_color(if reads { rgb(GAME_GLOW) } else { rgb(0xffffff) }),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("controller-stick-{}", stick.x)))
                        .absolute()
                        .left(px(centre_x - hit))
                        .top(px(centre_y - hit))
                        .size(px(hit * 2.))
                        .rounded_full()
                        .cursor_pointer()
                        .hover(|s| s.border_1().border_color(rgba(0xffffff60)))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, e: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                this.focus.focus(window, cx);
                                this.pointer = Some(Pointer::Stick {
                                    x: x_axis.clone(),
                                    start: e.position,
                                    dragged: false,
                                });
                            }),
                        ),
                );
        }
        let swatch = |colour: gpui_kit::Rgba, border: bool| {
            div()
                .size(px(10.))
                .rounded(px(2.))
                .when(!border, |d| d.bg(colour))
                .when(border, |d| d.border_2().border_color(colour))
        };
        let held: Vec<String> = self
            .held
            .iter()
            .map(|h| joker::label(h).to_owned())
            .collect();
        let legend = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(14.))
            .text_size(px(12.))
            .text_color(theme::description_foreground())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(swatch(tint(0x569cd6, 0xc0), false))
                    .child("sent to the game"),
            )
            // What the game reads is known from the PS2's pad word only.
            .when(self.system == "ps2", |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(swatch(rgba((GAME_GLOW << 8) | 0xff), true))
                        .child(if pad_known {
                            "the game reads"
                        } else {
                            "the game reads (set the pad word address)"
                        }),
                )
            })
            .when(build, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .child(swatch(rgba(0xffffffff), true))
                        .child("in the combination"),
                )
            })
            .when(!held.is_empty(), |d| {
                d.child(
                    div()
                        .id("controller-release")
                        .text_color(rgb(0x3794ff))
                        .cursor_pointer()
                        .child(format!("Release held ({})", held.join(", ")))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.held.clear();
                            this.push(cx);
                        })),
                )
            });
        let area_bounds = self.area.clone();
        div()
            .id("controller-stage")
            .relative()
            .flex_1()
            .min_w(px(0.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .p(px(16.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.focus.focus(window, cx)),
            )
            .child(
                canvas(move |b, _, _| area_bounds.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(picture)
            .child(legend)
            .into_any_element()
    }

    /// The Joker builder: the combination, the pad word, the codes to gate and the code.
    fn joker_panel(
        &self,
        pad_address: Option<u32>,
        game: &[String],
        connected: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if !joker::has_joker(&self.system) {
            return div()
                .id("controller-joker")
                .w(px(330.))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(8.))
                .p(px(12.))
                .border_l_1()
                .border_color(theme::widget_border())
                .text_size(px(12.))
                .child(section("Joker"))
                .child(div().text_color(theme::description_foreground()).child(
                    "Joker codes are built for the PS2 (its pad word) and the DS (its key registers). This console's \
                     games read their controllers their own way.",
                ))
                .into_any_element();
        }
        let ps2 = self.system == "ps2";
        let enc = self.enc();
        let weak = cx.entity().downgrade();
        let body = joker::code_lines(&self.body.read(cx).value());
        // The DS's keys are at fixed addresses, so its code needs no pad word.
        let code = if ps2 {
            pad_address.map(|a| {
                (
                    joker::joker_code(a, joker::pad_value(&self.combo, enc), &body, self.each),
                    body.len(),
                )
            })
        } else {
            (!self.combo.is_empty()).then(|| (joker::ds_joker_code(&self.combo, &body), body.len()))
        };
        let polarity = Button::new("controller-polarity")
            .label(if self.high {
                "Pressed = 1"
            } else {
                "Pressed = 0"
            })
            .dropdown_caret(true)
            .outline()
            .xsmall()
            .bg(theme::dropdown_bg())
            .border_color(theme::dropdown_border())
            .rounded(px(2.))
            .dropdown_menu(move |menu, _, _| {
                let (a, b) = (weak.clone(), weak.clone());
                menu.item(PopupMenuItem::new("Pressed = 0").on_click(move |_, _, cx| {
                    let _ = a.update(cx, |this, cx| {
                        this.high = false;
                        this.save(cx);
                        cx.notify();
                    });
                }))
                .item(PopupMenuItem::new("Pressed = 1").on_click(move |_, _, cx| {
                    let _ = b.update(cx, |this, cx| {
                        this.high = true;
                        this.save(cx);
                        cx.notify();
                    });
                }))
            });
        let can_find = connected && !self.finding && self.combo.len() >= 2;
        let candidates: Vec<_> = self
            .found
            .iter()
            .take(8)
            .enumerate()
            .map(|(i, c)| {
                let chosen = pad_address == Some(c.address);
                let c2 = c.clone();
                div()
                    .id(SharedString::from(format!("controller-candidate-{i}")))
                    .flex()
                    .gap(px(8.))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(3.))
                    .cursor_pointer()
                    .when(chosen, |d| d.bg(theme::list_active_selection()))
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(
                        div()
                            .font_family(theme::MONO_FONT)
                            .child(format!("{:08X}", c.address)),
                    )
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child(format!(
                                "{}{} · found live",
                                if c.enc.high {
                                    "pressed = 1"
                                } else {
                                    "pressed = 0"
                                },
                                if c.enc.swap { ", swapped" } else { "" }
                            )),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.choose(&c2, cx)))
            })
            .collect();
        let code_text = code.as_ref().map(|(lines, _)| lines.join("\n"));
        let gated = code.as_ref().is_some_and(|(_, n)| *n > 0);
        div()
            .id("controller-joker")
            .w(px(330.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(12.))
            .border_l_1()
            .border_color(theme::widget_border())
            .overflow_y_scroll()
            .text_size(px(12.))
            .child(section("Joker"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(
                        match &self.capturing {
                            Some(best) if !best.is_empty() => joker::combo_label(best),
                            _ => joker::combo_label(&self.combo),
                        },
                    ))
                    .child(
                        tool(
                            "controller-capture",
                            Some(icons::CIRCLE_FILLED),
                            if self.capturing.is_some() { "Press it…" } else { "Capture" },
                            self.capturing.is_some(),
                        )
                        .tooltip(|w, cx| {
                            Tooltip::new("Hold a combination on your keyboard or gamepad (or click it), then let go")
                                .build(w, cx)
                        })
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.capturing = if this.capturing.is_some() { None } else { Some(Vec::new()) };
                            cx.notify();
                        })),
                    )
                    .child(
                        parts::action_button("controller-clear", icons::CLEAR_ALL)
                            .tooltip(|w, cx| Tooltip::new("Clear the combination").build(w, cx))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.combo.clear();
                                this.save(cx);
                                cx.notify();
                            })),
                    ),
            )
            .when(ps2, |d| d.child(section("Pad word")))
            .when(ps2, |d| d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().w(px(100.)).child(Input::new(&self.address).xsmall()))
                    .child(polarity)
                    .child(
                        checkbox("controller-swap", self.swap, "Swap")
                            .tooltip(|w, cx| Tooltip::new("The two bytes are swapped").build(w, cx))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.swap = !this.swap;
                                this.save(cx);
                                cx.notify();
                            })),
                    ),
            ))
            .when(ps2, |d| d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        tool(
                            "controller-find",
                            Some(if self.finding { icons::LOADING } else { icons::SEARCH }),
                            if self.finding { "Finding…" } else { "Find live" },
                            false,
                        )
                        .when(!can_find, |d| d.opacity(0.5))
                        .tooltip(|w, cx| {
                            Tooltip::new("Hold the combination for a moment and find where the game keeps the pad word")
                                .build(w, cx)
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if can_find {
                                this.find_live(cx);
                            }
                        })),
                    )
                    .when_some(self.game_word, |d, w| {
                        d.child(
                            div()
                                .text_color(theme::description_foreground())
                                .child(format!("reads {w:04X}: {}", joker::combo_label(game))),
                        )
                    }),
            ))
            .when(ps2, |d| d.children(candidates))
            .when(!ps2, |d| {
                d.child(div().text_color(theme::description_foreground()).child(
                    "The DS's keys are read where the hardware keeps them (KEYINPUT, and X and Y where games copy \
                     them), so the code needs no pad word.",
                ))
            })
            .when_some(self.message.clone(), |d, m| {
                d.child(div().text_color(theme::description_foreground()).child(m))
            })
            .child(section("Codes to gate"))
            .child(Textarea::new(&self.body))
            .when(ps2, |d| d.child(checkbox("controller-each", self.each, "A compare before each line").on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.each = !this.each;
                    this.save(cx);
                    cx.notify();
                },
            ))))
            .child(section("Code"))
            .child(
                div()
                    .p(px(8.))
                    .rounded(px(3.))
                    .bg(theme::editor_bg())
                    .border_1()
                    .border_color(theme::widget_border())
                    .font_family(theme::MONO_FONT)
                    .text_size(px(12.))
                    .children(match &code {
                        Some((lines, _)) => lines.iter().map(|l| div().child(l.clone())).collect::<Vec<_>>(),
                        None => vec![
                            div()
                                .text_color(theme::description_foreground())
                                .child(if ps2 { "Set the pad word address." } else { "Pick the combination." }),
                        ],
                    }),
            )
            .child(
                div().flex().gap(px(6.)).child(
                    tool("controller-copy", None, "Copy", false)
                        .when(code_text.is_none(), |d| d.opacity(0.5))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(text) = &code_text {
                                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                this.message = Some(if gated {
                                    "Copied the Joker code.".into()
                                } else {
                                    "Copied the activator line: it gates whatever cheat comes after it.".into()
                                });
                                cx.notify();
                            }
                        })),
                ),
            )
            .into_any_element()
    }
}

impl Render for Controller {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(text) = self.pending_address.take() {
            self.address
                .update(cx, |s, cx| s.set_value(text, window, cx));
        }
        let message = |text: String| {
            div()
                .p(px(20.))
                .text_color(theme::description_foreground())
                .child(text)
                .into_any_element()
        };
        let connected = target::console(cx).is_some_and(|c| c.state == State::Connected);
        let Some(d) = target::description(cx).filter(|_| connected).cloned() else {
            return message("Start or attach an emulator to use its controller.".into());
        };
        let Some((port, device)) = self.port_and_device(cx) else {
            return message("This emulator has no controller ports.".into());
        };
        let system = d.system.as_ref().map(|s| s.id.clone()).unwrap_or_default();
        if self.system != system {
            // Another console: its own combination (a PS2 one has no DS buttons).
            let previous = std::mem::take(&mut self.combo);
            self.combos.insert(
                std::mem::replace(&mut self.system, system.clone()),
                previous,
            );
            self.combo = self.combos.remove(&system).unwrap_or_default();
            self.capturing = None;
            self.game_word = None;
            self.save(cx);
        }
        let key = (system.clone(), device.id.clone());
        if self.art.as_ref().map(|(k, _)| k) != Some(&key) {
            self.art = Some((key, art_for(&system, &device.id)));
        }
        let Some(art) = self.art.as_ref().and_then(|(_, a)| a.clone()) else {
            return message(format!(
                "The {} pack has no picture of {}.",
                d.system
                    .as_ref()
                    .map(|s| s.name.as_str())
                    .unwrap_or("console's"),
                device.name
            ));
        };
        if !self.focus.is_focused(window) && !self.keys.is_empty() {
            // Focus went elsewhere: let go of the keys.
            self.keys.clear();
            self.push(cx);
        }
        let live = input_mix::sent(cx, &port.id);
        let pad_address = self.pad_address(cx);
        let game: Vec<String> = self
            .game_word
            .map(|w| joker::pad_buttons(w, self.enc()))
            .unwrap_or_default();
        let collapsed = self.collapsed;
        let toolbar = self.toolbar(&d, &port, cx);
        let stage = self.stage(&art, &device, &live, &game, pad_address.is_some(), cx);
        let panel = (!collapsed).then(|| self.joker_panel(pad_address, &game, connected, cx));
        div()
            .id("controller")
            .key_context("Controller")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                let m = &e.keystroke.modifiers;
                if m.control || m.alt || m.platform {
                    return;
                }
                if this.on_key(&e.keystroke.key, true, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_up(cx.listener(|this, e: &KeyUpEvent, window, cx| {
                if this.on_key(&e.keystroke.key, false, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(toolbar)
            .child(div().flex_1().min_h_0().flex().child(stage).children(panel))
            .into_any_element()
    }
}
