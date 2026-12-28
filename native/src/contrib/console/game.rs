//! The game view (`web/src/contrib/console/gameView.tsx` and `inputMap.ts`): the target's screens, streamed
//! (Media.Frames as RGBA) and drawn as Describe lists them, played with the keyboard (the first controller port,
//! while the view has focus) and gamepads (gamepad n drives port n+1) through the bindings Console Setup saves in
//! `console.controllers`, else the defaults for the port's device: arrows, X/C/Z/S, Q/E, 1/3, Enter, Backspace,
//! A/D, and the standard gamepad layout.

use std::{
    cell::{Cell, RefCell},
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
    App, Bounds, ClickEvent, Context, FocusHandle, Focusable, Global, InteractiveElement,
    IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, ParentElement, Pixels, Point, Render, RenderImage, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Task, WeakEntity, Window, canvas, div, img,
    prelude::FluentBuilder, px, rgb,
};

use super::{
    cdp::{self, pb},
    input_map::{Pads, bindings_for, control_values, key_code},
    input_mix, screenshots, state_slots,
    target::{self, State},
};
use crate::{
    base::icons::{self, icon},
    platform::{
        commands::{self, Command},
        keybindings,
        menus::{self, MenuEntry},
    },
    theme,
    workbench::{full_screen, parts},
};

pub const GAME_VIEW: &str = "console.game";
const FULL_SCREEN: &str = "console.toggleFullScreen";
/// How long until an emulator without a picture is asked for it again, and what the view says meanwhile.
const PICTURE_AGAIN: Duration = Duration::from_millis(500);
const NO_PICTURE: &str = "Waiting for the game's picture…";
/// How long full screen says how to leave it.
const HINT: Duration = Duration::from_secs(4);

/// The Game view that is open, for the commands (there is one: groups share it).
struct Open(WeakEntity<GameView>);

impl Global for Open {}

/// Where a screen is drawn in the stage (its top-left corner from the stage's, and its size), for touches.
#[derive(Clone, Debug, PartialEq)]
struct Placed {
    screen: String,
    touch: bool,
    left: f32,
    top: f32,
    width: f32,
    height: f32,
    /// The screen's own size in pixels, which touches are given in.
    pixels: (f64, f64),
}

/// The screen pixel under `at` (relative to the stage), if it is on a touch screen.
fn touch_at(layout: &[Placed], at: (f32, f32)) -> Option<pb::Pointer> {
    let p = layout.iter().find(|p| {
        p.touch
            && at.0 >= p.left
            && at.0 < p.left + p.width
            && at.1 >= p.top
            && at.1 < p.top + p.height
    })?;
    let x = (((at.0 - p.left) / p.width) as f64 * p.pixels.0)
        .floor()
        .clamp(0., p.pixels.0 - 1.);
    let y = (((at.1 - p.top) / p.height) as f64 * p.pixels.1)
        .floor()
        .clamp(0., p.pixels.1 - 1.);
    Some(pb::Pointer {
        screen: p.screen.clone(),
        x,
        y,
        pressed: true,
    })
}

// ── Frames ───────────────────────────────────────────────────────────────────

/// The latest frame of each screen, made into an image by the stream and taken by the view when it draws.
struct Slot {
    image: Arc<RenderImage>,
    width: u32,
    height: u32,
    frame: u64,
    taken: bool,
}

/// A screen's next frame is made only once the view has taken the last one, so a slow view skips frames
/// and a hidden one costs nothing but the stream.
type Latest = Arc<Mutex<HashMap<String, Slot>>>;

struct Stream {
    address: String,
    alive: Arc<AtomicBool>,
    latest: Latest,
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
    /// Where each screen was drawn last, for the mouse on a touch screen.
    layout: Rc<RefCell<Vec<Placed>>>,
    /// The pen is down on a touch screen (the mouse button held there).
    pen: bool,
    /// Since when it fills the screen.
    full_screen: Option<Instant>,
    _poll: Task<()>,
}

/// Keeps each screen's newest frame for the view until the stream ends or the view lets go of it.
async fn stream_frames(
    mut stream: tonic::Streaming<pb::Frame>,
    latest: &Latest,
    alive: &AtomicBool,
    tx: &mpsc::UnboundedSender<Result<(), String>>,
) -> Result<(), tonic::Status> {
    while alive.load(Ordering::SeqCst) {
        let Some(frame) = stream.message().await? else {
            break;
        };
        // The view has not drawn this screen's last frame yet: skip this one.
        let waiting = latest
            .lock()
            .map(|l| l.get(&frame.screen).is_some_and(|s| !s.taken))
            .unwrap_or(true);
        if waiting {
            continue;
        }
        // Made into an image here, off the UI thread.
        let Some(image) = render_image(&frame) else {
            continue;
        };
        if let Ok(mut l) = latest.lock() {
            l.insert(
                frame.screen,
                Slot {
                    image,
                    width: frame.width,
                    height: frame.height,
                    frame: frame.frame,
                    taken: false,
                },
            );
        }
        let _ = tx.unbounded_send(Ok(()));
    }
    Ok(())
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
        let open = Open(cx.weak_entity());
        cx.set_global(open);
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
            layout: Rc::new(RefCell::new(Vec::new())),
            pen: false,
            full_screen: None,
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
        // A new connection counts its own frames: the last one's would keep the header on its frame and at 0 FPS.
        self.frame = 0;
        self.fps = None;
        self.fps_mark = (0, Instant::now());
        let Some(address) = address else { return };
        let Some(cdp) = target::connection(cx) else {
            return;
        };
        let latest: Latest = Arc::new(Mutex::new(HashMap::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let (tx, mut rx) = mpsc::unbounded::<Result<(), String>>();
        let (frames_latest, frames_alive) = (latest.clone(), alive.clone());
        cdp::spawn(async move {
            while frames_alive.load(Ordering::SeqCst) {
                let request = pb::FramesRequest {
                    format: pb::ImageFormat::Rgba8 as i32,
                    max_fps: 60,
                    ..Default::default()
                };
                let ended = match cdp.media_client().frames(request).await {
                    Ok(r) => {
                        stream_frames(r.into_inner(), &frames_latest, &frames_alive, &tx).await
                    }
                    Err(s) => Err(s),
                };
                // No game shows a picture (it has not started yet, or it ended): ask again.
                let problem = match ended {
                    Err(s) if s.code() != tonic::Code::FailedPrecondition => {
                        let _ = tx.unbounded_send(Err(cdp::describe(&s)));
                        return;
                    }
                    Err(_) => Err(NO_PICTURE.to_owned()),
                    Ok(()) => Ok(()),
                };
                if tx.unbounded_send(problem).is_err() {
                    return;
                }
                tokio::time::sleep(PICTURE_AGAIN).await;
            }
        });
        let task = cx.spawn(async move |this, cx| {
            while let Some(message) = rx.next().await {
                // The frame itself is taken when the view draws (`take_frames`).
                let alive = this.update(cx, |this, cx| {
                    this.problem = message.err();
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
            latest,
            _task: task,
        });
    }

    /// Takes the screens' new frames, which lets the stream make the next ones.
    fn take_frames(&mut self, cx: &mut App) {
        let Some(stream) = &self.stream else { return };
        let Ok(mut latest) = stream.latest.lock() else {
            return;
        };
        for (screen, slot) in latest.iter_mut().filter(|(_, s)| !s.taken) {
            slot.taken = true;
            self.frame = self.frame.max(slot.frame);
            if let Some((old, _, _)) = self.screens.insert(
                screen.clone(),
                (slot.image.clone(), slot.width, slot.height),
            ) {
                cx.drop_image(old, None);
            }
        }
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
            input_mix::send(cx, &port.id, values, input_mix::Source::Devices);
        }
    }

    /// The mouse on a touch screen (`web/src/contrib/console/gameView.tsx`'s `touchAt`): the pen, in that screen's
    /// pixels, while the left button is held there; lifted when it is let go or leaves the screen.
    fn touch(&mut self, at: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        let Some(d) = target::description(cx).cloned() else {
            return;
        };
        let Some(port) = d.input_ports.first() else {
            return;
        };
        let Some(control) = port
            .devices
            .iter()
            .find(|x| x.id == port.current_device)
            .and_then(|dev| {
                dev.controls
                    .iter()
                    .find(|c| c.kind == pb::InputControlKind::Pointer as i32)
            })
        else {
            return;
        };
        let pointer = self.stage.get().filter(|_| pressed).and_then(|b| {
            touch_at(
                &self.layout.borrow(),
                (f32::from(at.x - b.origin.x), f32::from(at.y - b.origin.y)),
            )
        });
        if pointer.is_none() && !self.pen {
            return;
        }
        self.pen = pointer.is_some();
        input_mix::send_pointer(cx, &port.id, &control.id, pointer);
    }

    /// Whether a point of the window is on a touch screen, where a double click is two touches.
    fn on_touch_screen(&self, at: Point<Pixels>) -> bool {
        self.stage.get().is_some_and(|b| {
            let at = (f32::from(at.x - b.origin.x), f32::from(at.y - b.origin.y));
            touch_at(&self.layout.borrow(), at).is_some()
        })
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
        self.take_frames(cx);
        let (state, paused, error) = target::console(cx)
            .map(|c| (c.state, c.paused.is_some(), c.error.clone()))
            .unwrap_or_default();
        let connected = state == State::Connected;
        let full = full_screen::is_on(cx, cx.entity_id());
        if !full {
            self.full_screen = None;
        } else if self.full_screen.is_none() {
            self.full_screen = Some(Instant::now());
            // Drawn again to take the hint away, also while the game is paused and sends no frames.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HINT).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        if full && matches!(state, State::Idle | State::Exited | State::Error) {
            // The game is over: back to where another can be started.
            window.defer(cx, full_screen::leave);
        }
        let hint = self.full_screen.is_some_and(|at| at.elapsed() < HINT);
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
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .when_some(renderer.filter(|_| connected), |d, r| d.child(muted(r)))
            .when(connected, |d| {
                let fps = if paused {
                    "paused".to_owned()
                } else {
                    self.fps
                        .map(|f| {
                            if f < 10. {
                                format!("{f:.1} FPS")
                            } else {
                                format!("{f:.0} FPS")
                            }
                        })
                        .unwrap_or_default()
                };
                d.child(muted(fps))
            })
            .child(muted(if connected {
                format!(
                    "{}frame {}",
                    size.map(|(w, h)| format!("{w}×{h} · ")).unwrap_or_default(),
                    self.frame
                )
            } else {
                format!("{state:?}").to_lowercase()
            }))
            .when(self.pad_count > 0, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_color(theme::description_foreground())
                        .child(
                            icon(icons::GAME, px(14.)).text_color(theme::description_foreground()),
                        )
                        .child(self.pad_count.to_string()),
                )
            })
            .child(div().flex_1())
            .children(super::sound::controls(cx))
            .when(connected, |d| {
                d.child(
                    parts::action_button("game-states", icons::HISTORY)
                        .when(state_slots::is_open(cx), |d| {
                            d.bg(theme::list_inactive_selection())
                        })
                        .tooltip(parts::command_tooltip("Save States", state_slots::SHOW))
                        .on_click(|_, window, cx| commands::execute(state_slots::SHOW, window, cx)),
                )
                .child(screenshots::button())
                .child(
                    parts::action_button("game-full-screen", icons::SCREEN_FULL)
                        .tooltip(parts::command_tooltip("Full Screen", FULL_SCREEN))
                        .on_click(|_, window, cx| commands::execute(FULL_SCREEN, window, cx)),
                )
                .child(
                    parts::action_button("game-controllers", icons::SETTINGS_GEAR)
                        .tooltip(|w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new("Controllers…").build(w, cx)
                        })
                        .on_click(|_, window, cx| {
                            commands::execute_with(
                                "console.setup",
                                Some("controllers".into()),
                                window,
                                cx,
                            )
                        }),
                )
                .child(
                    parts::action_button(
                        "game-pause",
                        if paused {
                            icons::DEBUG_CONTINUE
                        } else {
                            icons::DEBUG_PAUSE
                        },
                    )
                    .tooltip(parts::command_tooltip(
                        if paused { "Continue" } else { "Pause" },
                        if paused {
                            "console.resume"
                        } else {
                            "console.pause"
                        },
                    ))
                    .on_click(move |_, window, cx| {
                        commands::execute(
                            if paused {
                                "console.resume"
                            } else {
                                "console.pause"
                            },
                            window,
                            cx,
                        )
                    }),
                )
                .when(frame_advance, |d| {
                    d.child(
                        parts::action_button("game-advance", icons::DEBUG_STEP_OVER)
                            .tooltip(|w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new("Advance one frame")
                                    .build(w, cx)
                            })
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
        let shown: Vec<(Arc<RenderImage>, f32, Option<&pb::Screen>)> = if screens.is_empty() {
            self.screens
                .values()
                .map(|(i, w, h)| (i.clone(), *w as f32 / (*h).max(1) as f32, None))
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
                    Some((image.clone(), aspect, Some(s)))
                })
                .collect()
        };
        let total_aspect = shown
            .iter()
            .map(|(_, a, _)| 1. / a)
            .sum::<f32>()
            .max(0.0001);
        // Width so the stacked screens fill the stage's height, unless that is wider than the stage.
        let width = (stage.1 * (1. / total_aspect)).min(stage.0).max(1.);
        // Where each screen lands: the stack is centred in the stage.
        {
            let height: f32 = shown.iter().map(|(_, a, _)| width / a).sum();
            let (left, mut top) = ((stage.0 - width) / 2., (stage.1 - height) / 2.);
            let mut layout = self.layout.borrow_mut();
            layout.clear();
            for (_, aspect, screen) in &shown {
                let h = width / aspect;
                if let Some(s) = screen {
                    layout.push(Placed {
                        screen: s.id.clone(),
                        touch: s.touch,
                        left,
                        top,
                        width,
                        height: h,
                        pixels: (f64::from(s.width.max(1)), f64::from(s.height.max(1))),
                    });
                }
                top += h;
            }
        }
        let shown: Vec<(Arc<RenderImage>, f32)> =
            shown.into_iter().map(|(i, a, _)| (i, a)).collect();
        let stage_bounds = self.stage.clone();
        let this = cx.weak_entity();
        let picture = div()
            .id("game-stage")
            .key_context("Game")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    if e.click_count == 2 && !this.on_touch_screen(e.position) {
                        commands::execute(FULL_SCREEN, window, cx);
                    }
                    this.touch(e.position, true, cx);
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.pen {
                    this.touch(e.position, e.pressed_button == Some(MouseButton::Left), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, _, cx| this.touch(e.position, false, cx)),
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
                canvas(
                    move |b, _, cx| {
                        // Another size: drawn again for it, as a paused game sends no frame to do so.
                        if stage_bounds.replace(Some(b)) != Some(b) {
                            cx.defer(move |cx| {
                                let _ = this.update(cx, |_, cx| cx.notify());
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .when(focused && !full, |d| {
                        d.border_1().border_color(theme::focus_border())
                    })
                    .children(
                        shown
                            .into_iter()
                            // Stretched to the screen's aspect: its pixels need not be square.
                            .map(|(image, aspect)| {
                                img(image)
                                    .w(px(width))
                                    .h(px(width / aspect))
                                    .object_fit(ObjectFit::Fill)
                            }),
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
            })
            .when(hint, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(24.))
                        .px(px(12.))
                        .py(px(6.))
                        .rounded(px(4.))
                        .bg(gpui_kit::rgba(0x000000aa))
                        .text_color(rgb(0xffffff))
                        .child("Press Escape to leave full screen"),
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
            .when(!full, |d| d.child(toolbar).children(state_slots::row(cx)))
            .child(body)
    }
}

/// Fills the screen with the game (its view is opened if it is not), or goes back to the workbench.
fn toggle_full_screen(window: &mut Window, cx: &mut App) {
    let view = |cx: &App| {
        cx.try_global::<Open>()
            .and_then(|o| o.0.upgrade())
            .map(|v| v.entity_id())
    };
    if view(cx).is_some_and(|v| full_screen::is_on(cx, v)) {
        full_screen::leave(window, cx);
        return;
    }
    super::open_editor(GAME_VIEW, "Game", icons::DEVICE_DESKTOP, window, cx);
    if let Some(view) = view(cx) {
        full_screen::enter(view, window, cx);
    }
}

pub fn activate(cx: &mut App) {
    commands::register(
        cx,
        Command::new(FULL_SCREEN, "Toggle Full Screen Game", toggle_full_screen)
            .category("Run")
            .enabled(target::is_connected),
    );
    keybindings::register(cx, "alt+enter", FULL_SCREEN);
    menus::register(
        cx,
        MenuEntry::new("run", "4_views", 0., FULL_SCREEN).title("Full Screen Game"),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn touches_land_in_the_touch_screens_pixels() {
        let screen = |id: &str, touch, top| Placed {
            screen: id.into(),
            touch,
            left: 100.,
            top,
            width: 512.,
            height: 384.,
            pixels: (256., 192.),
        };
        let layout = [screen("top", false, 0.), screen("bottom", true, 384.)];
        // The top screen takes no touches; the bottom one's middle is (128, 96), its corner (255, 191).
        assert_eq!(touch_at(&layout, (300., 100.)), None);
        let p = touch_at(&layout, (356., 576.)).unwrap();
        assert_eq!(
            (p.screen.as_str(), p.x, p.y, p.pressed),
            ("bottom", 128., 96., true)
        );
        let corner = touch_at(&layout, (611.9, 767.9)).unwrap();
        assert_eq!((corner.x, corner.y), (255., 191.));
        assert_eq!(touch_at(&layout, (50., 500.)), None, "beside the screen");
    }
}
