//! The game view (`web/src/contrib/console/gameView.tsx` and `inputMap.ts`): the target's screens, streamed
//! (Media.Frames as RGBA) and drawn as Describe lists them, played with the keyboard (the first controller port,
//! while the view has focus) and gamepads (gamepad n drives port n+1) through the bindings Console Setup saves in
//! `console.controllers`, else the defaults for the port's device: arrows, X/C/Z/S, Q/E, 1/3, Enter, Backspace,
//! A/D, and the standard gamepad layout.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use futures::{StreamExt, channel::mpsc};
use gpui_kit::{
    App, Bounds, ClickEvent, Context, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, KeyUpEvent, MouseButton, ParentElement, Pixels, Render, RenderImage,
    SharedString, StatefulInteractiveElement, Styled, Task, Window, canvas, div, img,
    prelude::FluentBuilder, px, rgb,
};

use super::{
    cdp::{self, pb},
    target::{self, State},
};
use crate::{
    base::icons::{self, icon},
    platform::{commands, configuration},
    theme,
    workbench::parts,
};

pub const GAME_VIEW: &str = "console.game";

// ── Bindings (`inputMap.ts`) ─────────────────────────────────────────────────

/// Keys (as the web build names them, `KeyboardEvent.code`) to candidate control ids: the first the device has.
const DEFAULT_KEYS: &[(&str, &[&str])] = &[
    ("ArrowUp", &["up", "dpad-up"]),
    ("ArrowDown", &["down", "dpad-down"]),
    ("ArrowLeft", &["left", "dpad-left"]),
    ("ArrowRight", &["right", "dpad-right"]),
    ("KeyX", &["cross", "a"]),
    ("KeyC", &["circle", "b"]),
    ("KeyZ", &["square", "y"]),
    ("KeyS", &["triangle", "x"]),
    ("KeyQ", &["l1", "l"]),
    ("KeyE", &["r1", "r"]),
    ("Digit1", &["l2", "zl", "z"]),
    ("Digit3", &["r2", "zr"]),
    ("Enter", &["start"]),
    ("ShiftRight", &["select"]),
    ("Backspace", &["select"]),
    ("KeyA", &["l3"]),
    ("KeyD", &["r3"]),
];

/// The standard gamepad layout's buttons (`b<n>`) and sticks (`a<n>`) to candidate control ids.
const DEFAULT_GAMEPAD: &[(&str, &[&str])] = &[
    ("b0", &["cross", "a"]),
    ("b1", &["circle", "b"]),
    ("b2", &["square", "y"]),
    ("b3", &["triangle", "x"]),
    ("b4", &["l1", "l"]),
    ("b5", &["r1", "r"]),
    ("b6", &["l2", "zl", "z"]),
    ("b7", &["r2", "zr"]),
    ("b8", &["select"]),
    ("b9", &["start"]),
    ("b10", &["l3"]),
    ("b11", &["r3"]),
    ("b12", &["up", "dpad-up"]),
    ("b13", &["down", "dpad-down"]),
    ("b14", &["left", "dpad-left"]),
    ("b15", &["right", "dpad-right"]),
    ("a0", &["l-stick-x", "stick-x"]),
    ("a1", &["l-stick-y", "stick-y"]),
    ("a2", &["r-stick-x", "c-stick-x"]),
    ("a3", &["r-stick-y", "c-stick-y"]),
];

const DEAD_ZONE: f64 = 0.2;

fn is_axis(c: &pb::InputControl) -> bool {
    c.kind == pb::InputControlKind::Axis as i32 || c.kind == pb::InputControlKind::Trigger as i32
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bindings {
    pub keyboard: HashMap<String, String>,
    pub gamepad: HashMap<String, String>,
}

/// The defaults resolved against a device: each input bound to the first candidate the device has.
pub fn default_bindings(device: &pb::InputDevice) -> Bindings {
    let has = |id: &str, axis: bool| {
        device
            .controls
            .iter()
            .any(|c| c.id == id && is_axis(c) == axis)
    };
    let pick = |table: &[(&str, &[&str])], axis_inputs: bool| -> HashMap<String, String> {
        table
            .iter()
            .filter_map(|(input, ids)| {
                let axis = axis_inputs && input.starts_with('a');
                ids.iter()
                    .find(|id| has(id, axis))
                    .map(|id| (input.to_string(), id.to_string()))
            })
            .collect()
    };
    Bindings {
        keyboard: pick(DEFAULT_KEYS, false),
        gamepad: pick(DEFAULT_GAMEPAD, true),
    }
}

/// A port's bindings: what `console.controllers` saved for this console and port, else the defaults.
fn bindings_for(
    cx: &App,
    system: &str,
    port: &pb::InputPort,
    device: &pb::InputDevice,
) -> Bindings {
    let defaults = default_bindings(device);
    let saved = configuration::get(cx, "console.controllers");
    let table = |kind: &str| -> Option<HashMap<String, String>> {
        let t = saved.get(system)?.get(&port.id)?.get(kind)?.as_object()?;
        Some(
            t.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect(),
        )
    };
    Bindings {
        keyboard: table("keyboard").unwrap_or(defaults.keyboard),
        gamepad: table("gamepad").unwrap_or(defaults.gamepad),
    }
}

/// A gamepad's state as bindings name its inputs: pressed buttons, and axes -1..1 (down and right positive).
#[derive(Default, Clone)]
pub struct PadState {
    pub buttons: HashSet<u32>,
    pub axes: Vec<f64>,
}

/// The control values a device gets from held keys and a gamepad (`controlValues`): buttons 0 or 1, axes scaled into
/// the control's range (centre when untouched). Every control is included, so a state replaces the last.
pub fn control_values(
    device: &pb::InputDevice,
    bindings: &Bindings,
    keys: &HashSet<String>,
    pad: Option<&PadState>,
) -> HashMap<String, f64> {
    let mut values = HashMap::new();
    for c in &device.controls {
        if is_axis(c) {
            let rest = if c.kind == pb::InputControlKind::Trigger as i32 {
                c.min
            } else {
                ((c.min + c.max) / 2.).floor()
            };
            values.insert(c.id.clone(), rest);
        } else if c.kind == pb::InputControlKind::Button as i32 {
            values.insert(c.id.clone(), 0.);
        }
    }
    let control = |id: &str| device.controls.iter().find(|c| c.id == id);
    for (code, id) in &bindings.keyboard {
        if keys.contains(code)
            && values.contains_key(id)
            && let Some(c) = control(id)
        {
            values.insert(id.clone(), if is_axis(c) { c.max } else { 1. });
        }
    }
    if let Some(pad) = pad {
        for (input, id) in &bindings.gamepad {
            let Some(c) = control(id) else { continue };
            let (kind, rest) = input.split_at(1);
            let (num, half) = match rest.strip_suffix('+') {
                Some(n) => (n, Some(true)),
                None => match rest.strip_suffix('-') {
                    Some(n) => (n, Some(false)),
                    None => (rest, None),
                },
            };
            let Ok(n) = num.parse::<u32>() else { continue };
            if kind == "b" {
                if pad.buttons.contains(&n) {
                    values.insert(id.clone(), if is_axis(c) { c.max } else { 1. });
                }
            } else if kind == "a" {
                let v = pad.axes.get(n as usize).copied().unwrap_or(0.);
                match half {
                    Some(positive) => {
                        let amount = if positive { v.max(0.) } else { (-v).max(0.) };
                        if amount > 0. {
                            values.insert(
                                id.clone(),
                                if is_axis(c) {
                                    c.min + amount * (c.max - c.min)
                                } else {
                                    1.
                                },
                            );
                        }
                    }
                    None if is_axis(c) => {
                        values.insert(
                            id.clone(),
                            (c.min + (v + 1.) / 2. * (c.max - c.min)).round(),
                        );
                    }
                    None => {}
                }
            }
        }
    }
    values
}

/// A GPUI key as the web build's `KeyboardEvent.code` (what bindings are saved as).
fn key_code(key: &str) -> Option<String> {
    Some(match key {
        "up" => "ArrowUp".into(),
        "down" => "ArrowDown".into(),
        "left" => "ArrowLeft".into(),
        "right" => "ArrowRight".into(),
        "enter" => "Enter".into(),
        "backspace" => "Backspace".into(),
        "space" => "Space".into(),
        "tab" => "Tab".into(),
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphabetic()) => {
            format!("Key{}", k.to_uppercase())
        }
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_digit()) => format!("Digit{k}"),
        _ => return None,
    })
}

// ── Gamepads ─────────────────────────────────────────────────────────────────

/// Gamepads through gilrs (XInput on Windows), read as the standard layout the bindings name.
struct Pads {
    gilrs: Option<gilrs::Gilrs>,
}

impl Pads {
    fn new() -> Self {
        Self {
            gilrs: gilrs::Gilrs::new().ok(),
        }
    }

    /// Each connected pad's state, in order (pad n plays port n).
    fn read(&mut self) -> Vec<PadState> {
        use gilrs::{Axis, Button};
        let Some(g) = self.gilrs.as_mut() else {
            return Vec::new();
        };
        while g.next_event().is_some() {}
        const BUTTONS: [Button; 16] = [
            Button::South,
            Button::East,
            Button::West,
            Button::North,
            Button::LeftTrigger,
            Button::RightTrigger,
            Button::LeftTrigger2,
            Button::RightTrigger2,
            Button::Select,
            Button::Start,
            Button::LeftThumb,
            Button::RightThumb,
            Button::DPadUp,
            Button::DPadDown,
            Button::DPadLeft,
            Button::DPadRight,
        ];
        g.gamepads()
            .map(|(_, pad)| {
                let buttons = BUTTONS
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| pad.is_pressed(**b))
                    .map(|(i, _)| i as u32)
                    .collect();
                // The standard layout's Y axes point down; gilrs's point up.
                let axis = |a: Axis, flip: bool| {
                    let v = pad.value(a) as f64 * if flip { -1. } else { 1. };
                    if v.abs() < DEAD_ZONE { 0. } else { v }
                };
                PadState {
                    buttons,
                    axes: vec![
                        axis(Axis::LeftStickX, false),
                        axis(Axis::LeftStickY, true),
                        axis(Axis::RightStickX, false),
                        axis(Axis::RightStickY, true),
                    ],
                }
            })
            .collect()
    }
}

// ── Frames ───────────────────────────────────────────────────────────────────

/// The latest frame of each screen, written by the stream and taken by the view (a slow view skips frames).
type Latest = Arc<Mutex<HashMap<String, pb::Frame>>>;

struct Stream {
    address: String,
    alive: Arc<AtomicBool>,
    _task: Task<()>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::SeqCst);
    }
}

/// An RGBA frame as GPUI's image (it draws BGRA).
fn render_image(frame: &pb::Frame) -> Option<Arc<RenderImage>> {
    let (w, h) = (frame.width, frame.height);
    if w == 0 || h == 0 || frame.data.len() < (w * h * 4) as usize {
        return None;
    }
    let mut bgra = frame.data[..(w * h * 4) as usize].to_vec();
    for px in bgra.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let buffer = image::RgbaImage::from_raw(w, h, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(buffer)
    ])))
}

pub struct GameView {
    focus: FocusHandle,
    stream: Option<Stream>,
    screens: HashMap<String, (Arc<RenderImage>, u32, u32)>,
    frame: u64,
    fps: Option<f64>,
    fps_mark: (u64, Instant),
    problem: Option<String>,
    keys: HashSet<String>,
    sent: HashMap<String, HashMap<String, f64>>,
    pads: Pads,
    pad_count: usize,
    stage: Rc<Cell<Option<Bounds<Pixels>>>>,
    _poll: Task<()>,
}

impl GameView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // Gamepads have no events to wait on here: read them each 1/60 s while the view is open.
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if this.update(cx, |this, cx| this.push(cx)).is_err() {
                    break;
                }
            }
        });
        cx.on_release(|this: &mut Self, cx| {
            // Leaving the view lets go of everything held.
            this.keys.clear();
            this.pads = Pads { gilrs: None };
            this.push_all(cx, true);
        })
        .detach();
        Self {
            focus: cx.focus_handle(),
            stream: None,
            screens: HashMap::new(),
            frame: 0,
            fps: None,
            fps_mark: (0, Instant::now()),
            problem: None,
            keys: HashSet::new(),
            sent: HashMap::new(),
            pads: Pads::new(),
            pad_count: 0,
            stage: Rc::new(Cell::new(None)),
            _poll: poll,
        }
    }

    /// Starts streaming frames from the connected target (once per connection).
    fn follow(&mut self, cx: &mut Context<Self>) {
        let address = target::console(cx)
            .filter(|c| c.state == State::Connected)
            .and_then(|c| c.address.clone());
        if address.as_deref() == self.stream.as_ref().map(|s| s.address.as_str()) {
            return;
        }
        self.stream = None;
        for (_, (image, _, _)) in self.screens.drain() {
            cx.drop_image(image, None);
        }
        let Some(address) = address else { return };
        let Some(cdp) = target::connection(cx) else {
            return;
        };
        let latest: Latest = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let (tx, mut rx) = mpsc::unbounded::<Result<(), String>>();
        let (frames_latest, frames_alive) = (latest.clone(), alive.clone());
        cdp::spawn(async move {
            let request = pb::FramesRequest {
                format: pb::ImageFormat::Rgba8 as i32,
                max_fps: 60,
                ..Default::default()
            };
            let mut stream = match cdp.media_client().frames(request).await {
                Ok(r) => r.into_inner(),
                Err(s) => {
                    let _ = tx.unbounded_send(Err(cdp::describe(&s)));
                    return;
                }
            };
            let pending = Arc::new(AtomicBool::new(false));
            while frames_alive.load(Ordering::SeqCst) {
                match stream.message().await {
                    Ok(Some(frame)) => {
                        if let Ok(mut l) = frames_latest.lock() {
                            l.insert(frame.screen.clone(), frame);
                        }
                        // One wake-up at a time: the view takes whatever is latest when it gets to it.
                        if !pending.swap(true, Ordering::SeqCst) {
                            let _ = tx.unbounded_send(Ok(()));
                            pending.store(false, Ordering::SeqCst);
                        }
                    }
                    Ok(None) => break,
                    Err(s) => {
                        let _ = tx.unbounded_send(Err(cdp::describe(&s)));
                        break;
                    }
                }
            }
        });
        let task = cx.spawn(async move |this, cx| {
            while let Some(message) = rx.next().await {
                let frames: Vec<pb::Frame> = latest
                    .lock()
                    .map(|mut l| l.drain().map(|(_, f)| f).collect())
                    .unwrap_or_default();
                let alive = this.update(cx, |this, cx| {
                    match message {
                        Err(problem) => this.problem = Some(problem),
                        Ok(()) => {
                            for frame in frames {
                                if let Some(image) = render_image(&frame) {
                                    if let Some((old, _, _)) = this.screens.insert(
                                        frame.screen.clone(),
                                        (image, frame.width, frame.height),
                                    ) {
                                        cx.drop_image(old, None);
                                    }
                                    this.frame = this.frame.max(frame.frame);
                                }
                            }
                            this.problem = None;
                        }
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        self.stream = Some(Stream {
            address,
            alive,
            _task: task,
        });
    }

    /// Sends each port's state when it changed: the keyboard (port 1) and the gamepad for each port.
    fn push(&mut self, cx: &mut Context<Self>) {
        self.push_all(cx, false);
    }

    fn push_all(&mut self, cx: &mut App, force: bool) {
        let Some(d) = target::description(cx).cloned() else {
            return;
        };
        if !target::is_connected(cx) {
            return;
        }
        let system = d.system.as_ref().map(|s| s.id.clone()).unwrap_or_default();
        let pads = self.pads.read();
        self.pad_count = pads.len();
        for (i, port) in d.input_ports.iter().enumerate() {
            let Some(device) = port.devices.iter().find(|x| x.id == port.current_device) else {
                continue;
            };
            let pad = pads.get(i);
            if i > 0 && pad.is_none() {
                continue;
            }
            let bindings = bindings_for(cx, &system, port, device);
            let none = HashSet::new();
            let values = control_values(
                device,
                &bindings,
                if i == 0 { &self.keys } else { &none },
                pad,
            );
            if !force && self.sent.get(&port.id) == Some(&values) {
                continue;
            }
            self.sent.insert(port.id.clone(), values.clone());
            let request = pb::SetInputRequest {
                port: port.id.clone(),
                controls: values,
                ..Default::default()
            };
            target::call(
                cx,
                "Input.Set",
                |c| async move { c.input_client().set(request).await },
                |_, _| {},
            );
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let m = &event.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        let Some(code) = key_code(&event.keystroke.key) else {
            return;
        };
        if self.keys.insert(code) {
            self.push(cx);
        }
        cx.stop_propagation();
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(code) = key_code(&event.keystroke.key) else {
            return;
        };
        if self.keys.remove(&code) {
            self.push(cx);
        }
        cx.stop_propagation();
    }
}

impl Focusable for GameView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for GameView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow(cx);
        let (state, paused, error) = target::console(cx)
            .map(|c| (c.state, c.paused.is_some(), c.error.clone()))
            .unwrap_or_default();
        let connected = state == State::Connected;
        let d = target::description(cx).cloned();
        let focused = self.focus.is_focused(window);
        if !focused && !self.keys.is_empty() {
            // Focus went elsewhere: let go of the keys.
            self.keys.clear();
            self.push(cx);
        }

        // The emulator's frames per second of real time, from its frame counter, about once a second.
        let elapsed = self.fps_mark.1.elapsed();
        if elapsed >= Duration::from_secs(1) {
            let frames = self.frame.saturating_sub(self.fps_mark.0);
            self.fps = connected.then(|| frames as f64 / elapsed.as_secs_f64());
            self.fps_mark = (self.frame, Instant::now());
        }

        let title = d
            .as_ref()
            .map(|d| {
                let system = d
                    .system
                    .as_ref()
                    .map(|s| s.name.clone())
                    .unwrap_or_default();
                match d
                    .game
                    .as_ref()
                    .map(|g| {
                        if g.title.is_empty() {
                            g.serial.clone()
                        } else {
                            g.title.clone()
                        }
                    })
                    .filter(|t| !t.is_empty())
                {
                    Some(game) => format!("{system} · {game}"),
                    None => system,
                }
            })
            .unwrap_or_else(|| "Game".into());
        let renderer = d
            .as_ref()
            .map(|d| d.renderer.clone())
            .filter(|r| !r.is_empty());
        let screens: Vec<pb::Screen> = d.as_ref().map(|d| d.screens.clone()).unwrap_or_default();
        let size = screens
            .first()
            .and_then(|s| self.screens.get(&s.id))
            .or_else(|| self.screens.values().next())
            .map(|(_, w, h)| (*w, *h));
        let frame_advance = d.as_ref().is_some_and(|d| {
            d.capabilities
                .iter()
                .any(|c| c == "execution.frame-advance")
        });

        let muted = |text: String| {
            div()
                .text_color(theme::description_foreground())
                .child(text)
        };
        let toolbar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .py(px(3.))
            .bg(theme::editor_bg())
            .border_b_1()
            .border_color(theme::widget_border())
            .text_size(px(12.))
            .child(div().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title))
            .when_some(renderer.filter(|_| connected), |d, r| d.child(muted(r)))
            .when(connected, |d| {
                let fps = if paused { "paused".to_owned() } else { self.fps.map(|f| if f < 10. { format!("{f:.1} FPS") } else { format!("{f:.0} FPS") }).unwrap_or_default() };
                d.child(muted(fps))
            })
            .child(muted(if connected {
                format!("{}frame {}", size.map(|(w, h)| format!("{w}×{h} · ")).unwrap_or_default(), self.frame)
            } else {
                format!("{state:?}").to_lowercase()
            }))
            .when(self.pad_count > 0, |d| d.child(div().flex().items_center().gap(px(4.)).text_color(theme::description_foreground()).child(icon(icons::GAME, px(14.)).text_color(theme::description_foreground())).child(self.pad_count.to_string())))
            .child(div().flex_1())
            .when(connected, |d| {
                d.child(
                    parts::action_button("game-controllers", icons::SETTINGS_GEAR)
                        .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new("Controllers…").build(w, cx))
                        .on_click(|_, _, cx| crate::platform::output::log(cx, "Console Setup (controllers) has not moved to the native workbench yet; bindings come from console.controllers in settings.json.")),
                )
                .child(
                    parts::action_button("game-pause", if paused { icons::DEBUG_CONTINUE } else { icons::DEBUG_PAUSE })
                        .tooltip(parts::command_tooltip(if paused { "Continue" } else { "Pause" }, if paused { "console.resume" } else { "console.pause" }))
                        .on_click(move |_, window, cx| commands::execute(if paused { "console.resume" } else { "console.pause" }, window, cx)),
                )
                .when(frame_advance, |d| {
                    d.child(
                        parts::action_button("game-advance", icons::DEBUG_STEP_OVER)
                            .tooltip(|w, cx| gpui_kit::component::tooltip::Tooltip::new("Advance one frame").build(w, cx))
                            .on_click(|_, _, cx| target::frame_advance(cx)),
                    )
                })
            });

        // The picture: each screen, as large as the stage allows at its aspect, stacked as Describe lists them.
        let stage = self
            .stage
            .get()
            .map(|b| (f32::from(b.size.width), f32::from(b.size.height)))
            .unwrap_or((640., 480.));
        let shown: Vec<(Arc<RenderImage>, f32)> = if screens.is_empty() {
            self.screens
                .values()
                .map(|(i, w, h)| (i.clone(), *w as f32 / (*h).max(1) as f32))
                .collect()
        } else {
            screens
                .iter()
                .filter_map(|s| {
                    let (image, w, h) = self.screens.get(&s.id).or_else(|| {
                        (screens.len() == 1)
                            .then(|| self.screens.values().next())
                            .flatten()
                    })?;
                    let aspect = if s.aspect_x > 0 && s.aspect_y > 0 {
                        s.aspect_x as f32 / s.aspect_y as f32
                    } else {
                        *w as f32 / (*h).max(1) as f32
                    };
                    Some((image.clone(), aspect))
                })
                .collect()
        };
        let total_aspect = shown.iter().map(|(_, a)| 1. / a).sum::<f32>().max(0.0001);
        // Width so the stacked screens fill the stage's height, unless that is wider than the stage.
        let width = (stage.1 * (1. / total_aspect)).min(stage.0).max(1.);
        let stage_bounds = self.stage.clone();
        let picture = div()
            .id("game-stage")
            .key_context("Game")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus.focus(window, cx);
                    cx.notify();
                }),
            )
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(rgb(0x000000))
            .child(
                canvas(move |b, _, _| stage_bounds.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .when(focused, |d| {
                        d.border_1().border_color(theme::focus_border())
                    })
                    .children(
                        shown
                            .into_iter()
                            .map(|(image, aspect)| img(image).w(px(width)).h(px(width / aspect))),
                    ),
            )
            .when_some(self.problem.clone(), |d, p| {
                d.child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(4.))
                        .bg(gpui_kit::rgba(0x000000aa))
                        .text_color(theme::foreground())
                        .flex()
                        .gap(px(6.))
                        .child(icon(icons::WARNING, px(14.)).text_color(rgb(0xcca700)))
                        .child(p),
                )
            })
            .when(paused, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom(px(10.))
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(4.))
                        .bg(gpui_kit::rgba(0x000000aa))
                        .text_color(rgb(0xffffff))
                        .child("PAUSED"),
                )
            });

        let body = if connected {
            picture.into_any_element()
        } else {
            let message: SharedString = match state {
                State::Launching => "Starting the emulator…".into(),
                _ => error
                    .unwrap_or_else(|| "No emulator is running.".into())
                    .into(),
            };
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .bg(rgb(0x000000))
                .text_color(theme::description_foreground())
                .child(
                    icon(icons::DEVICE_DESKTOP, px(40.))
                        .text_color(theme::description_foreground()),
                )
                .child(message)
                .when(state != State::Launching, |d| {
                    d.child(
                        parts::primary_button("game-start", "Start Emulator…").on_click(
                            |_: &ClickEvent, window, cx| {
                                commands::execute("console.startConfiguration", window, cx)
                            },
                        ),
                    )
                })
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x000000))
            .child(toolbar)
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(id: &str, kind: pb::InputControlKind, min: f64, max: f64) -> pb::InputControl {
        pb::InputControl {
            id: id.into(),
            name: id.into(),
            kind: kind as i32,
            min,
            max,
            pressure: false,
        }
    }

    fn dualshock() -> pb::InputDevice {
        pb::InputDevice {
            id: "dualshock2".into(),
            name: "DualShock 2".into(),
            controls: vec![
                control("cross", pb::InputControlKind::Button, 0., 1.),
                control("up", pb::InputControlKind::Button, 0., 1.),
                control("start", pb::InputControlKind::Button, 0., 1.),
                control("l-stick-x", pb::InputControlKind::Axis, 0., 255.),
                control("l2", pb::InputControlKind::Button, 0., 1.),
            ],
        }
    }

    #[test]
    fn binds_defaults_to_the_controls_a_device_has() {
        let b = default_bindings(&dualshock());
        assert_eq!(b.keyboard.get("KeyX").map(String::as_str), Some("cross"));
        assert_eq!(b.keyboard.get("ArrowUp").map(String::as_str), Some("up"));
        assert_eq!(b.keyboard.get("Digit1").map(String::as_str), Some("l2"));
        assert_eq!(b.gamepad.get("a0").map(String::as_str), Some("l-stick-x"));
        assert!(!b.keyboard.contains_key("KeyC"), "no circle on this device");
    }

    #[test]
    fn turns_keys_and_pads_into_control_values() {
        let device = dualshock();
        let bindings = default_bindings(&device);
        let keys: HashSet<String> = ["KeyX".to_owned()].into();
        let v = control_values(&device, &bindings, &keys, None);
        assert_eq!(v["cross"], 1.);
        assert_eq!(v["start"], 0.);
        assert_eq!(
            v["l-stick-x"], 127.,
            "a stick rests in the middle, rounded down"
        );
        let pad = PadState {
            buttons: [9].into(),
            axes: vec![1.0],
        };
        let v = control_values(&device, &bindings, &HashSet::new(), Some(&pad));
        assert_eq!(v["start"], 1.);
        assert_eq!(v["l-stick-x"], 255.);
        assert_eq!(key_code("x").as_deref(), Some("KeyX"));
        assert_eq!(key_code("1").as_deref(), Some("Digit1"));
        assert_eq!(key_code("up").as_deref(), Some("ArrowUp"));
    }
}
