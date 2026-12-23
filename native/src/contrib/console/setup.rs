//! Console Setup (`web/src/contrib/console/setupEditor.tsx`): the controller, storage and accessory screens for
//! whatever console is attached. Each tab is drawn from the target's description (input ports and their devices,
//! storage slots, expansion slots), so it fits every console and every emulator.
//!
//! - Controllers: a port's device, its controller picture from the console's pack, and each control's keyboard
//!   key and gamepad input (click, then press; Delete clears, Escape cancels), with a live test of both.
//!   Bindings are saved in `console.controllers`, which the game view plays with.
//! - Memory Cards & Storage: each slot's medium, with New, Insert, Eject and Save Now (folder media too).
//! - Accessories: each expansion slot's option.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, ClickEvent, Context, ElementId, FocusHandle, Focusable, Global,
    InteractiveElement, IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, ParentElement,
    PathPromptOptions, Render, RenderImage, SharedString, StatefulInteractiveElement, Styled, Task,
    Window,
    component::{
        Disableable,
        menu::{DropdownMenu, PopupMenuItem},
    },
    div, img,
    prelude::FluentBuilder,
    px, rgb, rgba,
};
use serde_json::Value;

use super::{
    cdp::{self, Cdp, pb},
    input_map::{self, Bindings, PadState, Pads},
    target,
};
use crate::{
    base::icons::{self, Glyph, icon},
    platform::{commands, dialogs, output},
    theme,
};

pub const SETUP: &str = "console.setup";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Controllers,
    Storage,
    Accessories,
}

impl Tab {
    pub fn parse(text: &str) -> Option<Tab> {
        match text {
            "controllers" => Some(Tab::Controllers),
            "storage" => Some(Tab::Storage),
            "accessories" => Some(Tab::Accessories),
            _ => None,
        }
    }
}

/// The tab Console Setup shows next (`console.setup storage` opens it on storage).
struct Requested(Tab);
impl Global for Requested {}

pub fn request_tab(cx: &mut App, tab: Tab) {
    cx.set_global(Requested(tab));
    cx.refresh_windows();
}

// ── Controller pictures (the pack's `contributes.controllers`) ───────────────

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Stick {
    pub x: String,
    pub y: String,
    pub press: Option<String>,
    /// The centre, percent of the width and height.
    pub at: (f32, f32),
    /// How far the cap moves at full tilt, the cap's radius and the area it is grabbed in, percent of the width.
    pub travel: f32,
    pub cap: f32,
    pub radius: f32,
}

/// A button's outline on the picture, in the picture's own units (`width` × `height`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shape {
    Circle { cx: f32, cy: f32, r: f32 },
    Rect { x: f32, y: f32, w: f32, h: f32 },
}

#[derive(Clone)]
pub(super) struct Art {
    pub image: Arc<RenderImage>,
    pub width: f32,
    pub height: f32,
    /// Control id and its point, percent of the width and height.
    pub buttons: Vec<(String, f32, f32)>,
    pub sticks: Vec<Stick>,
    /// Outlines the pack draws some buttons with (the rest are a small circle at their point).
    pub shapes: HashMap<String, Shape>,
}

impl Art {
    /// A button's outline: the pack's, else a circle at its point.
    pub fn shape(&self, id: &str, x: f32, y: f32) -> Shape {
        self.shapes.get(id).copied().unwrap_or(Shape::Circle {
            cx: x / 100. * self.width,
            cy: y / 100. * self.height,
            r: self.width * 0.025,
        })
    }
}

/// An SVG picture drawn at `width` x `height` (the pack's coordinates for it), in GPUI's BGRA order.
fn render_svg(bytes: &[u8], width: f32, height: f32) -> Option<Arc<RenderImage>> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(bytes, &usvg::Options::default()).ok()?;
    let (w, h) = (width.round() as u32, height.round() as u32);
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    let size = tree.size();
    let transform = tiny_skia::Transform::from_scale(width / size.width(), height / size.height());
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    // Premultiplied RGBA from the rasteriser: straight alpha, then BGRA.
    let mut data = pixmap.take();
    for px in data.as_chunks_mut::<4>().0 {
        let a = px[3] as f32 / 255.;
        if a > 0. {
            for c in &mut px[..3] {
                *c = (*c as f32 / a).round().min(255.) as u8;
            }
        }
        px.swap(0, 2);
    }
    let image = image::RgbaImage::from_raw(w, h, data)?;
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(image)
    ])))
}

fn decode(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    for px in rgba.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(rgba)
    ])))
}

/// What the pack says about a device's picture (without the image).
fn art_entry(pack: &Value, device: &str) -> Option<Value> {
    let list = pack["contributes"]["controllers"].as_array()?;
    list.iter()
        .find(|a| a["device"] == device)
        .or_else(|| list.iter().find(|a| a["device"] == "*"))
        .cloned()
}

/// A device's picture from its console's installed pack.
pub(super) fn art_for(system: &str, device: &str) -> Option<Art> {
    let pack = crate::contrib::packs::for_console(system)?;
    let entry = art_entry(&pack.manifest, device)?;
    let f = |v: &Value| v.as_f64().map(|n| n as f32);
    let file = entry["image"].as_str()?;
    let bytes = crate::contrib::packs::read_file(&pack, file)?;
    let image = if file.to_ascii_lowercase().ends_with(".svg") {
        render_svg(&bytes, f(&entry["width"])?, f(&entry["height"])?)?
    } else {
        decode(&bytes)?
    };
    let mut buttons: Vec<(String, f32, f32)> = entry["buttons"]
        .as_object()?
        .iter()
        .filter_map(|(id, p)| Some((id.clone(), f(&p[0])?, f(&p[1])?)))
        .collect();
    buttons.sort_by(|a, b| a.0.cmp(&b.0));
    let sticks = entry["sticks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let radius = f(&s["radius"])?;
            Some(Stick {
                x: s["x"].as_str()?.into(),
                y: s["y"].as_str()?.into(),
                press: s["press"].as_str().map(Into::into),
                at: (f(&s["at"][0])?, f(&s["at"][1])?),
                travel: f(&s["travel"]).unwrap_or(radius * 0.6),
                cap: f(&s["cap"]).unwrap_or(radius * 0.6),
                radius,
            })
        })
        .collect();
    let shapes = entry["shapes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(id, s)| {
            let shape = match (f(&s["cx"]), f(&s["cy"]), f(&s["r"])) {
                (Some(cx), Some(cy), Some(r)) => Shape::Circle { cx, cy, r },
                _ => Shape::Rect {
                    x: f(&s["x"])?,
                    y: f(&s["y"])?,
                    w: f(&s["w"])?,
                    h: f(&s["h"])?,
                },
            };
            Some((id.clone(), shape))
        })
        .collect();
    Some(Art {
        image,
        width: f(&entry["width"])?,
        height: f(&entry["height"])?,
        buttons,
        sticks,
        shapes,
    })
}

// ── The editor ───────────────────────────────────────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Capture {
    Keyboard(String),
    /// The control, and the pad as it was when the capture began (what is already held does not count).
    Gamepad(String, Option<PadState>),
}

pub struct Setup {
    focus: FocusHandle,
    tab: Tab,
    port: Option<String>,
    capture: Option<Capture>,
    keys: HashSet<String>,
    pads: Pads,
    pad_states: Vec<PadState>,
    pad_names: Vec<String>,
    live: HashMap<String, f64>,
    /// The picture of the device shown, decoded once: (system, device) and the art.
    art: Option<((String, String), Option<Art>)>,
    message: Option<(bool, String)>,
    _poll: Task<()>,
}

fn is_axis(c: &pb::InputControl) -> bool {
    c.kind == pb::InputControlKind::Axis as i32 || c.kind == pb::InputControlKind::Trigger as i32
}

fn size_label(n: u64) -> String {
    let gb = 1u64 << 30;
    let trim = |v: f64| {
        let t = format!("{v:.1}");
        t.strip_suffix(".0").map(str::to_owned).unwrap_or(t)
    };
    if n >= gb {
        format!("{} GB", trim(n as f64 / gb as f64))
    } else {
        format!("{} MB", trim(n as f64 / (1u64 << 20) as f64))
    }
}

impl Setup {
    pub fn new(cx: &mut Context<Self>) -> Self {
        // Gamepads have no events to wait on here: read them each 1/60 s while the screen is open.
        let poll = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if this.update(cx, |this, cx| this.poll(cx)).is_err() {
                    break;
                }
            }
        });
        let tab = cx
            .try_global::<Requested>()
            .map(|r| r.0)
            .unwrap_or(Tab::Controllers);
        Self {
            focus: cx.focus_handle(),
            tab,
            port: None,
            capture: None,
            keys: HashSet::new(),
            pads: Pads::new(),
            pad_states: Vec::new(),
            pad_names: Vec::new(),
            live: HashMap::new(),
            art: None,
            message: None,
            _poll: poll,
        }
    }

    /// The system id, the port shown, its index and its device.
    fn current(&self, cx: &App) -> Option<(String, pb::InputPort, usize, pb::InputDevice)> {
        let d = target::description(cx)?;
        let system = d.system.as_ref().map(|s| s.id.clone()).unwrap_or_default();
        let index = self
            .port
            .as_ref()
            .and_then(|id| d.input_ports.iter().position(|p| &p.id == id))
            .unwrap_or(0);
        let port = d.input_ports.get(index)?.clone();
        let device = port
            .devices
            .iter()
            .find(|x| x.id == port.current_device)?
            .clone();
        Some((system, port, index, device))
    }

    fn poll(&mut self, cx: &mut Context<Self>) {
        let states = self.pads.read();
        let names = self.pads.names();
        let mut changed = names != self.pad_names;
        self.pad_names = names;
        if let Some((system, port, index, device)) = self.current(cx) {
            let pad = states.get(index);
            if let Some(Capture::Gamepad(control, baseline)) = self.capture.clone()
                && let Some(state) = pad
            {
                match baseline {
                    None => self.capture = Some(Capture::Gamepad(control, Some(state.clone()))),
                    Some(base) => {
                        let axis_control = device.controls.iter().find(|c| c.id == control);
                        let button = (0..32u32)
                            .find(|b| state.buttons.contains(b) && !base.buttons.contains(b));
                        let axis = state.axes.iter().enumerate().find(|(i, v)| {
                            v.abs() > 0.6 && base.axes.get(*i).copied().unwrap_or(0.).abs() < 0.3
                        });
                        let input = match (button, axis, axis_control) {
                            (Some(b), _, _) => Some(format!("b{b}")),
                            (None, Some((i, _)), Some(c)) if is_axis(c) => Some(format!("a{i}")),
                            (None, Some((i, v)), Some(_)) => {
                                Some(format!("a{i}{}", if *v > 0. { '+' } else { '-' }))
                            }
                            _ => None,
                        };
                        if let Some(input) = input {
                            let bindings = input_map::bindings_for(cx, &system, &port, &device);
                            let next = input_map::rebind(&bindings, true, &input, &control);
                            input_map::save_bindings(cx, &system, &port.id, Some(&next));
                            self.capture = None;
                            changed = true;
                        }
                    }
                }
            }
            let bindings = input_map::bindings_for(cx, &system, &port, &device);
            let live = input_map::control_values(&device, &bindings, &self.keys, pad);
            if live != self.live {
                self.live = live;
                changed = true;
            }
        }
        self.pad_states = states;
        if changed {
            cx.notify();
        }
    }

    fn say(&mut self, error: bool, text: impl Into<String>, cx: &mut Context<Self>) {
        let text = text.into();
        output::log(
            cx,
            if error {
                format!("[error] {text}")
            } else {
                text.clone()
            },
        );
        self.message = Some((error, text));
        cx.notify();
    }

    /// One call on the target; the description is read again afterwards, and failures show on the screen.
    fn run<T, Fut>(
        &mut self,
        what: &'static str,
        cx: &mut Context<Self>,
        request: impl FnOnce(Cdp) -> Fut,
        done: impl FnOnce(T, &mut Self, &mut Context<Self>) + 'static,
    ) where
        T: Send + 'static,
        Fut: Future<Output = Result<tonic::Response<T>, tonic::Status>> + Send + 'static,
    {
        let Some(c) = target::connection(cx) else {
            self.say(true, format!("{what}: no emulator is connected."), cx);
            return;
        };
        self.message = None;
        let task = cdp::run(request(c));
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Ok(reply)) => done(reply.into_inner(), this, cx),
                    Ok(Err(status)) if status.code() == tonic::Code::Unimplemented => this.say(
                        true,
                        format!("{what}: the emulator does not support this."),
                        cx,
                    ),
                    Ok(Err(status)) => {
                        this.say(true, format!("{what}: {}", cdp::describe(&status)), cx)
                    }
                    Err(e) => this.say(true, format!("{what}: {e}"), cx),
                }
                target::refresh_description(cx);
            });
        })
        .detach();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if let Some(Capture::Keyboard(control)) = self.capture.clone() {
            cx.stop_propagation();
            if key == "escape" {
                self.capture = None;
                cx.notify();
                return;
            }
            let Some((system, port, _, device)) = self.current(cx) else {
                return;
            };
            let bindings = input_map::bindings_for(cx, &system, &port, &device);
            let next = if matches!(key, "delete" | "backspace") {
                input_map::unbind(&bindings, &control)
            } else if let Some(code) = input_map::key_code(key) {
                input_map::rebind(&bindings, false, &code, &control)
            } else {
                return;
            };
            input_map::save_bindings(cx, &system, &port.id, Some(&next));
            self.capture = None;
            cx.notify();
            return;
        }
        if self.capture.is_some() && key == "escape" {
            self.capture = None;
            cx.stop_propagation();
            cx.notify();
            return;
        }
        let m = &event.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        if let Some(code) = input_map::key_code(key) {
            let bound = self.current(cx).is_some_and(|(system, port, _, device)| {
                input_map::bindings_for(cx, &system, &port, &device)
                    .keyboard
                    .contains_key(&code)
            });
            if bound {
                self.keys.insert(code);
                cx.stop_propagation();
                self.poll(cx);
            }
        }
    }

    fn on_key_up(&mut self, event: &KeyUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(code) = input_map::key_code(&event.keystroke.key)
            && self.keys.remove(&code)
        {
            self.poll(cx);
        }
    }

    // ── Controllers ──────────────────────────────────────────────────────────

    fn picture(
        &mut self,
        system: &str,
        device: &pb::InputDevice,
        bindings: &Bindings,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let key = (system.to_owned(), device.id.clone());
        if self.art.as_ref().map(|(k, _)| k) != Some(&key) {
            self.art = Some((key, art_for(system, &device.id)));
        }
        let art = self.art.as_ref()?.1.clone()?;
        let width = 520f32;
        let height = width * art.height / art.width;
        let control = |id: &str| device.controls.iter().find(|c| c.id == id);
        let capturing = match &self.capture {
            Some(Capture::Keyboard(c)) | Some(Capture::Gamepad(c, _)) => Some(c.clone()),
            None => None,
        };
        let describe = |id: &str| {
            let name = control(id).map(|c| c.name.clone()).unwrap_or(id.into());
            let key = input_map::input_for(&bindings.keyboard, id)
                .map(input_map::key_name)
                .unwrap_or("no key".into());
            let pad = input_map::input_for(&bindings.gamepad, id)
                .map(input_map::gamepad_input_name)
                .unwrap_or("no gamepad input".into());
            format!("{name}: {key}, {pad}. Click to bind a key.")
        };
        let mut stage = div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height))
            .my(px(8.))
            .child(
                img(art.image.clone())
                    .absolute()
                    .top_0()
                    .left_0()
                    .w(px(width))
                    .h(px(height)),
            );
        for stick in &art.sticks {
            let (Some(cx_), Some(cy_)) = (control(&stick.x), control(&stick.y)) else {
                continue;
            };
            let axis = |c: &pb::InputControl| {
                let centre = (c.min + c.max) / 2.;
                let half = ((c.max - c.min) / 2.).max(1.);
                let v = self.live.get(&c.id).copied().unwrap_or(centre);
                ((v - centre) / half).clamp(-1., 1.) as f32
            };
            let travel = stick.travel / 100. * width;
            let r = stick.cap / 100. * width;
            let x = stick.at.0 / 100. * width + axis(cx_) * travel;
            let y = stick.at.1 / 100. * height + axis(cy_) * travel;
            let pressed = stick
                .press
                .as_ref()
                .is_some_and(|p| self.live.get(p).copied().unwrap_or(0.) > 0.);
            let moved = axis(cx_).abs() + axis(cy_).abs() > 0.05;
            let press = stick.press.clone().filter(|p| control(p).is_some());
            let selected = press.is_some() && press == capturing;
            stage = stage.child(
                div()
                    .id(ElementId::Name(format!("setup-stick-{}", stick.x).into()))
                    .absolute()
                    .left(px(x - r))
                    .top(px(y - r))
                    .size(px(r * 2.))
                    .rounded_full()
                    .border_2()
                    .cursor_pointer()
                    .border_color(if selected {
                        rgb(0xffa500)
                    } else {
                        rgba(0xffffffa0)
                    })
                    .bg(if moved || pressed {
                        rgba(0x3794ffb0)
                    } else {
                        rgba(0x00000040)
                    })
                    .when_some(press, |d, p| {
                        let tip = format!("{} / {}. {}", cx_.name, cy_.name, describe(&p));
                        d.tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                        })
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.capture = Some(Capture::Keyboard(p.clone()));
                                this.focus.focus(window, cx);
                                cx.notify();
                            },
                        ))
                    }),
            );
        }
        for (id, x, y) in &art.buttons {
            if control(id).is_none() {
                continue;
            }
            let bound = input_map::input_for(&bindings.keyboard, id).is_some()
                || input_map::input_for(&bindings.gamepad, id).is_some();
            let active = self.live.get(id).copied().unwrap_or(0.) > 0.;
            let selected = capturing.as_deref() == Some(id.as_str());
            let size = 16.;
            let tip = describe(id);
            let id_ = id.clone();
            stage = stage.child(
                div()
                    .id(ElementId::Name(format!("setup-spot-{id}").into()))
                    .absolute()
                    .left(px(x / 100. * width - size / 2.))
                    .top(px(y / 100. * height - size / 2.))
                    .size(px(size))
                    .rounded_full()
                    .border_2()
                    .cursor_pointer()
                    .border_color(if selected {
                        rgb(0xffa500)
                    } else if bound {
                        rgba(0xffffffd0)
                    } else {
                        rgba(0xf48771d0)
                    })
                    .bg(if selected {
                        rgba(0xffa500c0)
                    } else if active {
                        rgba(0x3794ffff)
                    } else {
                        rgba(0x00000060)
                    })
                    .tooltip(move |w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.capture = Some(Capture::Keyboard(id_.clone()));
                        this.focus.focus(window, cx);
                        cx.notify();
                    })),
            );
        }
        Some(stage.into_any_element())
    }

    fn controllers(&mut self, d: &pb::TargetDescription, cx: &mut Context<Self>) -> AnyElement {
        let Some((system, port, index, device)) = self.current(cx) else {
            return muted("This console describes no controller ports.").into_any_element();
        };
        let bindings = input_map::bindings_for(cx, &system, &port, &device);
        let weak = cx.entity().downgrade();

        let ports = div()
            .flex()
            .gap(px(4.))
            .mb(px(10.))
            .children(d.input_ports.iter().map(|p| {
                let id = p.id.clone();
                tab_button(
                    format!("setup-port-{}", p.id),
                    icons::GAME,
                    p.name.clone(),
                    p.id == port.id,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.port = Some(id.clone());
                    this.capture = None;
                    cx.notify();
                }))
            }));

        let device_name = device.name.clone();
        let devices = port.devices.clone();
        let port_id = port.id.clone();
        let current_device = port.current_device.clone();
        let device_menu = drop_button("setup-device", device_name)
            .disabled(devices.len() < 2)
            .dropdown_menu(move |mut menu, _, _| {
                for dv in &devices {
                    let (weak, port_id, dv_id) = (weak.clone(), port_id.clone(), dv.id.clone());
                    menu = menu.item(
                        PopupMenuItem::new(dv.name.clone())
                            .checked(dv.id == current_device)
                            .on_click(move |_, _, cx| {
                                let request = pb::SetInputDeviceRequest {
                                    port: port_id.clone(),
                                    device: dv_id.clone(),
                                };
                                let _ = weak.update(cx, |this, cx| {
                                    this.run(
                                            "Device",
                                            cx,
                                            |c| async move {
                                                c.input_client().set_device(request).await
                                            },
                                            |_, _, _| {},
                                        )
                                });
                            }),
                    );
                }
                menu
            });
        let pad_text = match self.pad_names.get(index) {
            Some(name) => format!("Gamepad {}: {name}", index + 1),
            None => format!("Gamepad {} not connected", index + 1),
        };
        let reset_system = system.clone();
        let reset_port = port.id.clone();
        let row = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child("Device")
            .child(device_menu)
            .child(muted(pad_text))
            .child(div().flex_1())
            .child(
                button("setup-reset", None, "Reset to Defaults", false).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        input_map::save_bindings(cx, &reset_system, &reset_port, None);
                        this.capture = None;
                        this.say(false, "Defaults restored.", cx);
                    },
                )),
            );

        let picture = self.picture(&system, &device, &bindings, cx);

        let header = |t: &'static str, w: Option<f32>| {
            div()
                .when_some(w, |d, w| d.w(px(w)).flex_none())
                .when(w.is_none(), |d| d.flex_1())
                .text_color(theme::description_foreground())
                .child(t)
        };
        let mut table = div().flex().flex_col().mt(px(6.)).child(
            div()
                .flex()
                .gap(px(8.))
                .py(px(4.))
                .border_b_1()
                .border_color(theme::widget_border())
                .child(header("Control", None))
                .child(header("Keyboard", Some(120.)))
                .child(header("Gamepad", Some(170.)))
                .child(header("Live", Some(90.))),
        );
        for c in &device.controls {
            // A touch screen is the mouse on it in the Game view, not a key.
            if c.kind == pb::InputControlKind::Pointer as i32 {
                table = table.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .py(px(3.))
                        .child(div().flex_1().min_w(px(0.)).child(c.name.clone()))
                        .child(
                            div()
                                .text_color(theme::description_foreground())
                                .child("The mouse on it in the Game view: press to touch, drag to move the pen"),
                        ),
                );
                continue;
            }
            let key = input_map::input_for(&bindings.keyboard, &c.id).map(input_map::key_name);
            let pad =
                input_map::input_for(&bindings.gamepad, &c.id).map(input_map::gamepad_input_name);
            let key_capturing = self.capture == Some(Capture::Keyboard(c.id.clone()));
            let pad_capturing =
                matches!(&self.capture, Some(Capture::Gamepad(id, _)) if *id == c.id);
            let value = self.live.get(&c.id).copied().unwrap_or(0.);
            let axis = is_axis(c);
            let centre = if axis && c.kind != pb::InputControlKind::Trigger as i32 {
                (c.min + c.max) / 2.
            } else {
                c.min
            };
            let active = if axis {
                (value - centre).abs() > (c.max - c.min) * 0.05
            } else {
                value > 0.
            };
            let (k_id, p_id) = (c.id.clone(), c.id.clone());
            let fraction = ((value - c.min) / (c.max - c.min).max(1.)).clamp(0., 1.) as f32;
            table = table.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .py(px(3.))
                    .when(active, |d| d.bg(theme::list_hover()))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .flex()
                            .gap(px(6.))
                            .child(c.name.clone())
                            .when(axis, |d| d.child(muted(format!("{}–{}", c.min, c.max)))),
                    )
                    .child(
                        div().w(px(120.)).flex_none().child(
                            bind_button(
                                format!("setup-key-{}", c.id),
                                if key_capturing {
                                    "Press a key…".into()
                                } else {
                                    key.unwrap_or("—".into()).into()
                                },
                                key_capturing,
                            )
                            .tooltip(|w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "Click, then press a key (Delete clears, Escape cancels)",
                                )
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.capture = Some(Capture::Keyboard(k_id.clone()));
                                this.focus.focus(window, cx);
                                cx.notify();
                            })),
                        ),
                    )
                    .child(
                        div().w(px(170.)).flex_none().child(
                            bind_button(
                                format!("setup-pad-{}", c.id),
                                if pad_capturing {
                                    "Press a button…".into()
                                } else {
                                    pad.unwrap_or("—".into()).into()
                                },
                                pad_capturing,
                            )
                            .tooltip(|w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "Click, then press a button or move a stick on the gamepad (Escape cancels)",
                                )
                                .build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.capture = Some(Capture::Gamepad(p_id.clone(), None));
                                this.focus.focus(window, cx);
                                cx.notify();
                            })),
                        ),
                    )
                    .child(div().w(px(90.)).flex_none().child(if axis {
                        div()
                            .w(px(80.))
                            .h(px(6.))
                            .rounded(px(3.))
                            .bg(theme::input_bg())
                            .child(
                                div()
                                    .h_full()
                                    .rounded(px(3.))
                                    .w(px(80. * fraction))
                                    .bg(rgb(0x3794ff)),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .size(px(10.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::widget_border())
                            .when(active, |d| d.bg(rgb(0x89d185)))
                            .into_any_element()
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .child(ports)
            .child(row)
            .children(picture)
            .child(table)
            .child(muted(
                "Bindings are kept per console and port. Press keys or gamepad buttons here to test them; in the \
                 Game view the keyboard plays the first port while the game has focus.",
            ).mt(px(12.)))
            .into_any_element()
    }

    // ── Storage ──────────────────────────────────────────────────────────────

    fn create(
        &mut self,
        slot: pb::StorageSlot,
        format: pb::StorageFormat,
        size: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = format.extensions.is_empty();
        let dir = slot
            .current
            .as_ref()
            .and_then(|m| Path::new(&m.path).parent().map(Path::to_path_buf))
            .unwrap_or_else(documents);
        let name = if folder {
            slot.id.clone()
        } else {
            format!(
                "{}{}",
                slot.id,
                format.extensions.first().cloned().unwrap_or_default()
            )
        };
        let answer = dialogs::prompt_for_new_path(cx, &dir, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = answer.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let request = pb::CreateStorageRequest {
                    slot: slot.id.clone(),
                    format: format.id.clone(),
                    size,
                    path: path.to_string_lossy().into_owned(),
                    insert: true,
                };
                let name = slot.name.clone();
                this.run(
                    "New",
                    cx,
                    |c| async move { c.storage_client().create(request).await },
                    move |_, this, cx| {
                        this.say(
                            false,
                            format!("Made {} and put it in {name}.", path.display()),
                            cx,
                        )
                    },
                );
            });
        })
        .detach();
    }

    fn insert(
        &mut self,
        slot: pb::StorageSlot,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: !folder,
                directories: folder,
                multiple: false,
                prompt: Some(format!("Insert into {}", slot.name).into()),
            },
        );
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = answer.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let format = if folder {
                    slot.formats
                        .iter()
                        .find(|f| f.extensions.is_empty())
                        .map(|f| f.id.clone())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let request = pb::InsertStorageRequest {
                    slot: slot.id.clone(),
                    path: path.to_string_lossy().into_owned(),
                    format,
                    read_only: false,
                };
                let name = slot.name.clone();
                this.run(
                    "Insert",
                    cx,
                    |c| async move { c.storage_client().insert(request).await },
                    move |_, this, cx| {
                        this.say(false, format!("{} is in {name}.", path.display()), cx)
                    },
                );
            });
        })
        .detach();
    }

    fn storage(&mut self, d: &pb::TargetDescription, cx: &mut Context<Self>) -> AnyElement {
        if d.storage.is_empty() {
            return muted("This emulator reports no memory cards, hard disks or other save media.")
                .into_any_element();
        }
        let weak = cx.entity().downgrade();
        let mut list = div().flex().flex_col();
        for slot in &d.storage {
            let disk = slot.kind == pb::StorageKind::HardDisk as i32;
            let folder_format = slot
                .formats
                .iter()
                .find(|f| f.extensions.is_empty() && f.id == "folder")
                .cloned();
            let file_format = slot
                .formats
                .iter()
                .find(|f| !f.extensions.is_empty())
                .or(slot.formats.first())
                .cloned();
            let current = match &slot.current {
                Some(m) => {
                    let folder = slot
                        .formats
                        .iter()
                        .find(|f| f.id == m.format)
                        .is_some_and(|f| f.extensions.is_empty());
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(icon(
                            if folder { icons::FOLDER } else { icons::FILE },
                            px(14.),
                        ))
                        .child(mono(if m.path.is_empty() {
                            "(a card without a file)".to_owned()
                        } else {
                            m.path.clone()
                        }))
                        .child(muted(format!("· {}", size_label(m.size))))
                        .when(m.read_only, |d| d.child(muted("· read-only")))
                }
                None => div().child(muted("Empty")),
            };
            let id = |what: &str| format!("setup-{what}-{}", slot.id);
            let mut buttons = div().flex().flex_wrap().gap(px(8.));
            if let Some(format) = file_format.clone() {
                if format.sizes.len() > 1 {
                    let (weak, slot_, format_) = (weak.clone(), slot.clone(), format.clone());
                    buttons = buttons.child(
                        drop_button_id(id("new"), format!("New {}…", format.name)).dropdown_menu(
                            move |mut menu, _, _| {
                                for (i, size) in format_.sizes.iter().enumerate() {
                                    let (weak, slot, format, size) =
                                        (weak.clone(), slot_.clone(), format_.clone(), *size);
                                    let label = if i == 0 {
                                        format!("{} (default)", size_label(size))
                                    } else {
                                        size_label(size)
                                    };
                                    menu = menu.item(PopupMenuItem::new(label).on_click(
                                        move |_, window, cx| {
                                            let _ = weak.update(cx, |this, cx| {
                                                this.create(
                                                    slot.clone(),
                                                    format.clone(),
                                                    size,
                                                    window,
                                                    cx,
                                                )
                                            });
                                        },
                                    ));
                                }
                                menu
                            },
                        ),
                    );
                } else {
                    let (slot_, size) = (slot.clone(), format.sizes.first().copied().unwrap_or(0));
                    buttons = buttons.child(
                        button(id("new"), Some(icons::NEW_FILE), "New…", true).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.create(slot_.clone(), format.clone(), size, window, cx)
                            }),
                        ),
                    );
                }
            }
            let slot_ = slot.clone();
            buttons = buttons.child(
                button(id("insert"), Some(icons::FOLDER_OPENED), "Insert…", false).on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.insert(slot_.clone(), false, window, cx)
                    }),
                ),
            );
            if let Some(format) = folder_format {
                let (slot_a, slot_b) = (slot.clone(), slot.clone());
                let size = format.sizes.first().copied().unwrap_or(0);
                buttons = buttons
                    .child(
                        button(
                            id("new-folder"),
                            Some(icons::NEW_FOLDER),
                            "New Folder…",
                            false,
                        )
                        .tooltip(move |w, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(format!(
                                "A folder of saves ({})",
                                format.name
                            ))
                            .build(w, cx)
                        })
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                let format = slot_a
                                    .formats
                                    .iter()
                                    .find(|f| f.extensions.is_empty() && f.id == "folder")
                                    .cloned()
                                    .unwrap_or_default();
                                this.create(slot_a.clone(), format, size, window, cx)
                            },
                        )),
                    )
                    .child(
                        button(
                            id("insert-folder"),
                            Some(icons::FOLDER),
                            "Insert Folder…",
                            false,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, window, cx| {
                                this.insert(slot_b.clone(), true, window, cx)
                            },
                        )),
                    );
            }
            let has = slot.current.is_some();
            let (eject_slot, eject_name) = (slot.id.clone(), slot.name.clone());
            let (flush_slot, flush_name) = (slot.id.clone(), slot.name.clone());
            buttons = buttons
                .child(
                    button(id("eject"), Some(icons::DEBUG_DISCONNECT), "Eject", false)
                        .when(!has, |b| b.opacity(0.5).cursor_default())
                        .when(has, |b| {
                            b.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                let request = pb::EjectStorageRequest {
                                    slot: eject_slot.clone(),
                                };
                                let name = eject_name.clone();
                                this.run(
                                    "Eject",
                                    cx,
                                    |c| async move { c.storage_client().eject(request).await },
                                    move |_, this, cx| {
                                        this.say(false, format!("Ejected {name}."), cx)
                                    },
                                );
                            }))
                        }),
                )
                .child(
                    button(id("flush"), Some(icons::SAVE), "Save Now", false)
                        .when(!has, |b| b.opacity(0.5).cursor_default())
                        .when(has, |b| {
                            b.tooltip(|w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(
                                    "Write the card to its file now",
                                )
                                .build(w, cx)
                            })
                            .on_click(cx.listener(
                                move |this, _: &ClickEvent, _, cx| {
                                    let request = pb::FlushStorageRequest {
                                        slot: flush_slot.clone(),
                                    };
                                    let name = flush_name.clone();
                                    this.run(
                                        "Save",
                                        cx,
                                        |c| async move { c.storage_client().flush(request).await },
                                        move |_, this, cx| {
                                            this.say(false, format!("{name} saved."), cx)
                                        },
                                    );
                                },
                            ))
                        }),
                );
            // The PS2's cards and disks can be looked into, by their files.
            let browser = match pb::StorageKind::try_from(slot.kind) {
                _ if d.system.as_ref().is_none_or(|s| s.id != "ps2") => None,
                Ok(pb::StorageKind::MemoryCard) => Some("console.memoryCardBrowser"),
                Ok(pb::StorageKind::HardDisk) => Some("console.hddBrowser"),
                _ => None,
            };
            if let Some(command) = browser
                && let Some(m) = slot.current.as_ref().filter(|m| !m.path.is_empty())
            {
                let path = m.path.clone();
                buttons = buttons.child(
                    button(id("browse"), Some(icons::SEARCH), "Browse", false).on_click(
                        move |_, window, cx| {
                            commands::execute_with(command, Some(path.clone().into()), window, cx)
                        },
                    ),
                );
            }
            list = list.child(
                card(
                    if disk { icons::SERVER } else { icons::SAVE },
                    slot.name.clone(),
                    if slot.hot_swap {
                        "can be swapped while playing"
                    } else {
                        "swap while stopped"
                    },
                )
                .child(current)
                .child(buttons),
            );
        }
        list.child(muted(
            "Ejecting or swapping saves the card to its own file first; stopping the emulator from Studio saves \
             every card.",
        ))
        .into_any_element()
    }

    // ── Accessories ──────────────────────────────────────────────────────────

    fn accessories(&mut self, d: &pb::TargetDescription, cx: &mut Context<Self>) -> AnyElement {
        if d.expansions.is_empty() {
            return muted(
                "This emulator reports no expansion slots or accessories (expansion paks, controller paks, add-ons).",
            )
            .into_any_element();
        }
        let weak = cx.entity().downgrade();
        let mut list = div().flex().flex_col();
        for slot in &d.expansions {
            let current = slot.options.iter().find(|o| o.id == slot.current).cloned();
            let options = slot.options.clone();
            let (weak, slot_id, current_id) = (weak.clone(), slot.id.clone(), slot.current.clone());
            let menu = drop_button_id(
                format!("setup-expansion-{}", slot.id),
                current
                    .as_ref()
                    .map(|o| o.name.clone())
                    .unwrap_or_else(|| slot.current.clone()),
            )
            .dropdown_menu(move |mut menu, _, _| {
                for o in &options {
                    let (weak, slot_id, option, name) =
                        (weak.clone(), slot_id.clone(), o.id.clone(), o.name.clone());
                    let label = if o.requires_reset {
                        format!("{} (needs a reset)", o.name)
                    } else {
                        o.name.clone()
                    };
                    menu = menu.item(
                        PopupMenuItem::new(label)
                            .checked(o.id == current_id)
                            .on_click(move |_, _, cx| {
                                let request = pb::SetExpansionRequest {
                                    slot: slot_id.clone(),
                                    option: option.clone(),
                                    reset: false,
                                };
                                let name = name.clone();
                                let _ = weak.update(cx, |this, cx| {
                                    this.run(
                                        "Accessory",
                                        cx,
                                        |c| async move { c.expansions_client().set(request).await },
                                        move |reply: pb::SetExpansionReply, this, cx| {
                                            if reply.pending_reset {
                                                this.say(
                                                    false,
                                                    format!(
                                                        "{name} takes effect at the next reset."
                                                    ),
                                                    cx,
                                                )
                                            } else {
                                                this.say(false, format!("{name} is in."), cx)
                                            }
                                        },
                                    )
                                });
                            }),
                    );
                }
                menu
            });
            list = list.child(
                card(
                    icons::EXTENSIONS,
                    slot.name.clone(),
                    if slot.location == "console" {
                        "on the console".to_owned()
                    } else {
                        slot.location.clone()
                    },
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(menu)
                        .when_some(current.filter(|o| !o.description.is_empty()), |d, o| {
                            d.child(muted(o.description).flex_1().min_w(px(0.)))
                        }),
                ),
            );
        }
        list.into_any_element()
    }
}

fn documents() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join("Documents"))
        .unwrap_or_default()
}

// ── Pieces ───────────────────────────────────────────────────────────────────

fn muted(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .text_color(theme::description_foreground())
        .child(text.into())
}

fn mono(text: impl Into<SharedString>) -> gpui_kit::Div {
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(3.))
        .bg(theme::input_bg())
        .font_family(theme::MONO_FONT)
        .text_size(px(12.5))
        .child(text.into())
}

fn card(
    glyph: Glyph,
    title: impl Into<SharedString>,
    note: impl Into<SharedString>,
) -> gpui_kit::Div {
    div()
        .border_1()
        .border_color(theme::widget_border())
        .rounded(px(8.))
        .px(px(18.))
        .py(px(14.))
        .mb(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon(glyph, px(18.)).text_color(theme::foreground()))
                .child(
                    div()
                        .text_size(px(15.))
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(title.into()),
                )
                .child(muted(note)),
        )
}

fn button(
    id: impl Into<SharedString>,
    glyph: Option<Glyph>,
    label: impl Into<SharedString>,
    primary: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let fg = if primary {
        theme::button_fg()
    } else {
        theme::foreground()
    };
    div()
        .id(ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(5.))
        .px(px(11.))
        .py(px(4.))
        .rounded(px(2.))
        .cursor_pointer()
        .text_color(fg)
        .when(primary, |d| {
            d.bg(theme::button_bg())
                .hover(|s| s.bg(theme::button_hover()))
        })
        .when(!primary, |d| {
            d.bg(theme::input_bg())
                .hover(|s| s.bg(theme::dropdown_border()))
        })
        .when_some(glyph, |d, g| d.child(icon(g, px(14.)).text_color(fg)))
        .child(label.into())
}

fn bind_button(
    id: String,
    label: SharedString,
    capturing: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(ElementId::Name(id.into()))
        .px(px(8.))
        .py(px(2.))
        .min_w(px(60.))
        .rounded(px(3.))
        .border_1()
        .cursor_pointer()
        .font_family(theme::MONO_FONT)
        .text_size(px(12.5))
        .border_color(if capturing {
            theme::focus_border()
        } else {
            theme::widget_border()
        })
        .bg(if capturing {
            theme::list_hover()
        } else {
            theme::input_bg()
        })
        .hover(|s| s.border_color(theme::focus_border()))
        .child(label)
}

fn tab_button(
    id: String,
    glyph: Glyph,
    label: impl Into<SharedString>,
    active: bool,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let fg = if active {
        theme::tab_active_fg()
    } else {
        theme::tab_inactive_fg()
    };
    div()
        .id(ElementId::Name(id.into()))
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(10.))
        .py(px(5.))
        .cursor_pointer()
        .text_color(fg)
        .border_b_2()
        .border_color(if active {
            theme::focus_border()
        } else {
            rgba(0)
        })
        .hover(|s| s.text_color(theme::tab_active_fg()))
        .child(icon(glyph, px(14.)).text_color(fg))
        .child(label.into())
}

fn drop_button(
    id: &'static str,
    label: impl Into<SharedString>,
) -> gpui_kit::component::button::Button {
    drop_button_id(id.to_owned(), label)
}

fn drop_button_id(
    id: String,
    label: impl Into<SharedString>,
) -> gpui_kit::component::button::Button {
    use gpui_kit::component::Sizable;
    gpui_kit::component::button::Button::new(ElementId::Name(id.into()))
        .label(label)
        .dropdown_caret(true)
        .small()
}

impl Focusable for Setup {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Setup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(Requested(tab)) = cx.try_global::<Requested>() {
            let tab = *tab;
            cx.remove_global::<Requested>();
            self.tab = tab;
        }
        let root = div()
            .id("console-setup")
            .track_focus(&self.focus)
            .key_context("ConsoleSetup")
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !this.focus.is_focused(window) {
                        this.focus.focus(window, cx);
                    }
                }),
            )
            .size_full()
            .overflow_y_scroll()
            .bg(theme::editor_bg())
            .text_color(theme::foreground());
        let connected = target::is_connected(cx);
        let Some(d) = target::description(cx).cloned().filter(|_| connected) else {
            return root
                .flex()
                .items_center()
                .justify_center()
                .child(muted("Start or attach an emulator to set up its console."))
                .into_any_element();
        };
        let system = d
            .system
            .as_ref()
            .map(|s| s.name.clone())
            .unwrap_or_default();
        let emulator = target::console(cx)
            .and_then(|c| c.hello.as_ref().map(|h| h.emulator_name.clone()))
            .unwrap_or_default();
        let tabs = [
            (Tab::Controllers, icons::GAME, "Controllers".to_owned()),
            (
                Tab::Storage,
                icons::SAVE,
                match d.storage.len() {
                    0 => "Memory Cards & Storage".to_owned(),
                    n => format!("Memory Cards & Storage  {n}"),
                },
            ),
            (
                Tab::Accessories,
                icons::EXTENSIONS,
                match d.expansions.len() {
                    0 => "Accessories".to_owned(),
                    n => format!("Accessories  {n}"),
                },
            ),
        ];
        let tab_bar = div()
            .flex()
            .gap(px(4.))
            .mb(px(16.))
            .border_b_1()
            .border_color(theme::widget_border())
            .children(tabs.into_iter().map(|(t, glyph, label)| {
                tab_button(
                    format!("setup-tab-{t:?}").to_lowercase(),
                    glyph,
                    label,
                    t == self.tab,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if this.tab != t {
                        this.message = None;
                    }
                    this.tab = t;
                    this.capture = None;
                    cx.notify();
                }))
            }));
        let body = match self.tab {
            Tab::Controllers => self.controllers(&d, cx),
            Tab::Storage => self.storage(&d, cx),
            Tab::Accessories => self.accessories(&d, cx),
        };
        root.child(
            div()
                .max_w(px(900.))
                .mx_auto()
                .px(px(32.))
                .py(px(28.))
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(10.))
                        .mb(px(14.))
                        .child(div().text_size(px(26.)).child(system))
                        .child(muted(emulator).mb(px(4.))),
                )
                .child(tab_bar)
                .when_some(self.message.clone(), |d, (error, text)| {
                    d.child(
                        div()
                            .mb(px(12.))
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if error {
                                rgb(0xbe1100)
                            } else {
                                theme::widget_border()
                            })
                            .bg(if error {
                                rgba(0x5a1d1d80)
                            } else {
                                theme::input_bg()
                            })
                            .child(text),
                    )
                })
                .child(body),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_the_web_build() {
        assert_eq!(size_label(8 << 20), "8 MB");
        assert_eq!(size_label(40 << 30), "40 GB");
        assert_eq!(size_label(3 << 29), "1.5 GB");
    }

    #[test]
    fn reads_the_packs_controller_picture() {
        let pack = crate::contrib::packs::for_console("ps2").expect("the PS2 pack");
        let entry = art_entry(&pack.manifest, "dualshock2")
            .expect("the PS2 pack has a DualShock 2 picture");
        assert!(
            crate::contrib::packs::read_file(&pack, entry["image"].as_str().unwrap()).is_some()
        );
        let art = art_for("ps2", "dualshock2").expect("decodes");
        assert!(art.buttons.iter().any(|(id, _, _)| id == "cross"));
        assert_eq!(art.sticks.len(), 2);
        assert_eq!(
            art.shapes.get("cross"),
            Some(&Shape::Circle {
                cx: 759.,
                cy: 340.,
                r: 34.
            })
        );
        assert!(matches!(art.shapes.get("l1"), Some(Shape::Rect { .. })));
        // A console without a picture for the device.
        assert!(art_for("gb", "dualshock2").is_none());
        // The DS's picture is an SVG, drawn here.
        let ds = art_for("nds", "ds-lite").expect("the DS pack's SVG draws");
        assert_eq!(ds.width, 1200.);
    }

    #[test]
    fn tabs_parse() {
        assert_eq!(Tab::parse("storage"), Some(Tab::Storage));
        assert_eq!(Tab::parse("nope"), None);
    }
}
