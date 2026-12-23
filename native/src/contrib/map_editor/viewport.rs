//! The map in 3D: drawn off the UI thread, at half its size while something moves and in full once it rests. The
//! mouse selects, drags the handles on what is selected and moves the camera; the keys fly it.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui_kit::{
    App, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    ParentElement, Pixels, Point, Render, RenderImage, ScrollDelta, ScrollEvent, Styled,
    StyledImage, Window, canvas, div, img, prelude::FluentBuilder, px, rgba,
};
use map_editor::{
    gizmo::{self, Gizmo, Handle, Tool},
    matrix::{Matrix, Vec3, position_of, scale_of, yaw_of},
    render::{self, Camera, Frame, View},
    scene::{Layer, Scene, Target},
    zipper::geo::At,
};
use serde_json::{Value, json};

use super::maps::Map;
use crate::{
    platform::{configuration, notifications},
    theme,
    workbench::page,
};

pub const BACKGROUND: [u8; 3] = [0x26, 0x2B, 0x33];
pub const OUTLINE: [u8; 3] = [0xFF, 0xB0, 0x30];
pub const CHANNEL: &str = "Map Editor";
/// After this long without a change it is drawn in full.
const REST: Duration = Duration::from_millis(140);
const TICK: Duration = Duration::from_millis(16);
/// A press that moves less than this is a click.
const CLICK: f32 = 4.;
const LABELS: usize = 150;

/// What is selected, known again after an edit has moved everything along.
#[derive(Clone, PartialEq, Debug)]
pub enum Pick {
    Placed { at: At, model: String },
    Point(String),
}

impl Pick {
    pub fn of(scene: &Scene, target: Target) -> Self {
        match target {
            Target::Instance(i) => Self::Placed {
                at: scene.instances[i].at,
                model: scene.instances[i].model.clone(),
            },
            Target::Point(i) => Self::Point(scene.points[i].name.clone()),
        }
    }

    pub fn target(&self, scene: &Scene) -> Option<Target> {
        match self {
            Self::Placed { at, model } => scene
                .instances
                .iter()
                .position(|i| i.at == *at && i.model == *model)
                .map(Target::Instance),
            Self::Point(name) => scene
                .points
                .iter()
                .position(|p| p.name == *name)
                .map(Target::Point),
        }
    }
}

/// The edit that puts a thing where `m` says. `turned`: not only its place changed.
pub fn move_op(pick: &Pick, m: &Matrix, turned: bool) -> Value {
    let position = position_of(m);
    match pick {
        Pick::Point(name) => json!({ "op": "movePoint", "name": name, "position": position }),
        Pick::Placed { at: At::Geo(i), .. } if turned => {
            json!({ "op": "moveInstance", "geoIndex": i, "matrix": m })
        }
        Pick::Placed { at: At::Geo(i), .. } => {
            json!({ "op": "moveInstance", "geoIndex": i, "position": position })
        }
        Pick::Placed {
            at: At::Clutter(i), ..
        } => {
            let mut op = json!({ "op": "moveClutter", "clutterIndex": i, "position": position });
            if turned {
                op["yaw"] = json!(yaw_of(m));
                op["scale"] = json!(scale_of(m));
            }
            op
        }
    }
}

enum Drag {
    Orbit(Vec3),
    Look,
    Pan(f32),
    Handle {
        handle: Handle,
        item: usize,
        start: Matrix,
        now: Matrix,
    },
}

struct Press {
    drag: Drag,
    from: [f32; 2],
    last: [f32; 2],
    moved: bool,
}

pub struct Viewport {
    map: Entity<Map>,
    focus: FocusHandle,
    pub camera: Camera,
    framed: bool,
    pub tool: Tool,
    pub hidden: Vec<Layer>,
    pub selected: Option<Pick>,
    /// The model the next click puts on what is under the mouse.
    pub placing: Option<String>,
    press: Option<Press>,
    hover: Option<Handle>,
    /// Where a dragged thing was let go, until the scene has it there.
    settling: Option<(usize, Matrix)>,
    keys: HashSet<String>,
    fast: bool,
    flying: bool,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    scale: f32,
    frame: Option<Frame>,
    image: Option<Arc<RenderImage>>,
    drawing: bool,
    stale: bool,
    changed: Instant,
    /// The last picture was a full one.
    full: bool,
}

impl Viewport {
    pub fn new(map: Entity<Map>, cx: &mut Context<Self>) -> Self {
        cx.observe(&map, |this, map, cx| {
            if map.read(cx).is_current() {
                this.settling = None;
            }
            this.frame_once(cx);
            // What is selected may be gone. A new thing is not in the scene yet.
            let m = map.read(cx);
            if let (true, Some(scene), Some(pick)) = (m.is_current(), &m.scene, &this.selected)
                && pick.target(scene).is_none()
            {
                this.selected = None;
            }
            this.redraw(cx);
        })
        .detach();
        cx.on_release(|this, cx| {
            if let Some(image) = this.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        let mut this = Self {
            map,
            focus: cx.focus_handle(),
            camera: Camera::framing([-50.; 3], [50.; 3]),
            framed: false,
            tool: Tool::Move,
            hidden: vec![Layer::Sky],
            selected: None,
            placing: None,
            press: None,
            hover: None,
            settling: None,
            keys: HashSet::new(),
            fast: false,
            flying: false,
            bounds: Rc::default(),
            scale: 1.,
            frame: None,
            image: None,
            drawing: false,
            stale: true,
            changed: Instant::now(),
            full: false,
        };
        this.frame_once(cx);
        this
    }

    /// The first scene is shown whole.
    fn frame_once(&mut self, cx: &App) {
        if !self.framed
            && let Some(scene) = &self.map.read(cx).scene
        {
            self.camera = Camera::framing(scene.min, scene.max);
            self.framed = true;
        }
    }

    fn scene(&self, cx: &App) -> Option<Arc<Scene>> {
        self.map.read(cx).scene.clone()
    }

    pub fn target(&self, cx: &App) -> Option<Target> {
        self.selected.as_ref()?.target(self.scene(cx)?.as_ref())
    }

    /// The view's size in points: what the mouse and the handles are measured in.
    fn size(&self) -> [usize; 2] {
        self.bounds.get().map_or([1, 1], |b| {
            [b.size.width, b.size.height].map(|v| f32::from(v).max(1.) as usize)
        })
    }

    fn at(&self, p: Point<Pixels>) -> [f32; 2] {
        let o = self
            .bounds
            .get()
            .map_or_else(Default::default, |b| b.origin);
        [f32::from(p.x - o.x), f32::from(p.y - o.y)]
    }

    /// A place in the view as one in the last picture.
    fn in_frame(&self, [x, y]: [f32; 2]) -> Option<(&Frame, [f32; 2])> {
        let frame = self.frame.as_ref()?;
        let [w, h] = self.size();
        let [fw, fh] = frame.size;
        Some((frame, [x * fw as f32 / w as f32, y * fh as f32 / h as f32]))
    }

    pub fn select(&mut self, pick: Option<Pick>, cx: &mut Context<Self>) {
        self.selected = pick;
        self.hover = None;
        self.redraw(cx);
    }

    pub fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.tool = tool;
        self.placing = None;
        self.hover = None;
        self.redraw(cx);
    }

    pub fn toggle_layer(&mut self, layer: Layer, cx: &mut Context<Self>) {
        match self.hidden.iter().position(|l| *l == layer) {
            Some(i) => {
                self.hidden.remove(i);
            }
            None => self.hidden.push(layer),
        }
        self.redraw(cx);
    }

    /// Shows what is selected from near, or the whole map.
    pub fn frame_selected(&mut self, cx: &mut Context<Self>) {
        let Some(scene) = self.scene(cx) else { return };
        match self.target(cx).and_then(|t| scene.item(&t)) {
            Some(i) => {
                let at = position_of(&scene.items[i].matrix);
                self.camera.frame(at.map(|v| v - 6.), at.map(|v| v + 6.));
            }
            None => self.camera.frame(scene.min, scene.max),
        }
        self.redraw(cx);
    }

    /// Where a place in the world is in the window.
    #[cfg(test)]
    pub fn on_screen(&self, p: Vec3) -> [f32; 2] {
        let [x, y, _] = self.camera.project(p, self.size()).expect("in sight");
        let o = self.bounds.get().expect("drawn").origin;
        [x + f32::from(o.x), y + f32::from(o.y)]
    }

    /// How long the arrows on a thing there are.
    #[cfg(test)]
    pub fn arrow(&self, at: Vec3) -> f32 {
        let m = map_editor::matrix::compose(at, 0., 1.);
        let g = Gizmo::new(Tool::Move, &self.camera, self.size(), &m, false).expect("in sight");
        g.length()
    }

    // ── Edits ────────────────────────────────────────────────────────────────

    /// Makes an edit; what goes wrong is said in a notification.
    pub fn edit(&mut self, op: &Value, cx: &mut Context<Self>) -> Option<Value> {
        match self.map.update(cx, |m, cx| m.edit(op, cx)) {
            Ok(answer) => Some(answer),
            Err(e) => {
                self.settling = None;
                notifications::error(cx, e, CHANNEL);
                None
            }
        }
    }

    pub fn delete(&mut self, cx: &mut Context<Self>) {
        let op = match &self.selected {
            Some(Pick::Placed { at: At::Geo(i), .. }) => {
                json!({ "op": "deleteInstance", "geoIndex": i })
            }
            Some(Pick::Placed {
                at: At::Clutter(i), ..
            }) => {
                json!({ "op": "deleteClutter", "clutterIndex": i })
            }
            Some(Pick::Point(name)) => json!({ "op": "removePoint", "name": name }),
            None => return,
        };
        if self.edit(&op, cx).is_some() {
            self.select(None, cx);
        }
    }

    /// Copies what is selected to beside it, and selects the copy.
    pub fn duplicate(&mut self, cx: &mut Context<Self>) {
        let (Some(scene), Some(pick)) = (self.scene(cx), self.selected.clone()) else {
            return;
        };
        let Some(item) = pick.target(&scene).and_then(|t| scene.item(&t)) else {
            return;
        };
        let m = scene.items[item].matrix;
        let mut to = position_of(&m);
        to[0] += 2.;
        match pick {
            Pick::Placed {
                at: At::Geo(i),
                model,
            } => {
                let op = json!({ "op": "duplicateInstance", "geoIndex": i, "position": to });
                self.make(&op, model, cx);
            }
            Pick::Placed { model, .. } => {
                let op = json!({ "op": "addClutter", "model": model, "position": to,
                    "yaw": yaw_of(&m), "scale": scale_of(&m) });
                self.make(&op, model, cx);
            }
            Pick::Point(name) => {
                let Some(p) = scene.points.iter().find(|p| p.name == name) else {
                    return;
                };
                let taken = |n: &str| scene.points.iter().any(|p| p.name.eq_ignore_ascii_case(n));
                let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
                let new = (1..10_000)
                    .map(|n| format!("{stem}{n}"))
                    .find(|n| !taken(n))
                    .unwrap_or_default();
                let op = json!({ "op": "addPoint", "name": new, "kind": p.kind.name(),
                    "team": p.team, "position": to });
                if self.edit(&op, cx).is_some() {
                    self.select(Some(Pick::Point(new)), cx);
                }
            }
        }
    }

    /// Makes an edit that adds something, and selects that.
    fn make(&mut self, op: &Value, model: String, cx: &mut Context<Self>) {
        let Some(answer) = self.edit(op, cx) else {
            return;
        };
        let index = |key: &str| answer[key].as_u64().map(|i| i as usize);
        let at = index("newGeoIndex")
            .map(At::Geo)
            .or(index("newClutterIndex").map(At::Clutter));
        if let Some(at) = at {
            self.select(Some(Pick::Placed { at, model }), cx);
        }
    }

    fn place(&mut self, model: String, position: Vec3, cx: &mut Context<Self>) {
        // What the map scatters already is scattered; the rest are props.
        let clutter = self.scene(cx).is_some_and(|s| {
            s.instances
                .iter()
                .any(|i| matches!(i.at, At::Clutter(_)) && i.model == model)
        });
        let op = if clutter {
            "addClutter"
        } else {
            "placeInstance"
        };
        let op = json!({ "op": op, "model": model, "position": position });
        self.make(&op, model, cx);
    }

    // ── The mouse and the keys ───────────────────────────────────────────────

    fn gizmo(&self, cx: &App) -> Option<(Gizmo, usize, Matrix)> {
        let scene = self.scene(cx)?;
        let target = self.target(cx)?;
        let item = scene.item(&target)?;
        let mut m = scene.items[item].matrix;
        if let Some(Press {
            drag: Drag::Handle { now, .. },
            ..
        }) = &self.press
        {
            m = *now;
        } else if let Some((i, now)) = &self.settling
            && *i == item
        {
            m = *now;
        }
        let flat = matches!(target, Target::Point(_));
        let g = Gizmo::new(self.tool, &self.camera, self.size(), &m, flat)?;
        Some((g, item, m))
    }

    /// What the camera goes round: what is under the mouse, else a place ahead.
    fn pivot(&self, at: [f32; 2]) -> Vec3 {
        self.in_frame(at)
            .and_then(|(f, [x, y])| f.place_at(x, y))
            .unwrap_or_else(|| {
                let f = self.camera.forward();
                std::array::from_fn(|k| self.camera.eye[k] + f[k] * 60.)
            })
    }

    fn far(&self, p: Vec3) -> f32 {
        map_editor::scene::length(map_editor::scene::sub(p, self.camera.eye)).max(1.)
    }

    fn down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let at = self.at(e.position);
        let drag = match e.button {
            MouseButton::Left => {
                let hit = self.gizmo(cx).and_then(|(g, item, m)| {
                    let handle = g.hit(&self.camera, self.size(), at[0], at[1])?;
                    Some(Drag::Handle {
                        handle,
                        item,
                        start: m,
                        now: m,
                    })
                });
                hit.unwrap_or_else(|| Drag::Orbit(self.pivot(at)))
            }
            MouseButton::Right => Drag::Look,
            MouseButton::Middle => Drag::Pan(self.far(self.pivot(at))),
            _ => return,
        };
        self.press = Some(Press {
            drag,
            from: at,
            last: at,
            moved: false,
        });
        self.redraw(cx);
    }

    fn moved(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        let at = self.at(e.position);
        let size = self.size();
        let Some(mut press) = self.press.take() else {
            let hover = self
                .gizmo(cx)
                .and_then(|(g, ..)| g.hit(&self.camera, size, at[0], at[1]));
            if hover != self.hover {
                self.hover = hover;
                self.redraw(cx);
            }
            return;
        };
        // Let go outside the window.
        if e.pressed_button.is_none() {
            return self.redraw(cx);
        }
        if !press.moved && (at[0] - press.from[0]).hypot(at[1] - press.from[1]) < CLICK {
            self.press = Some(press);
            return;
        }
        press.moved = true;
        let [dx, dy] = [at[0] - press.last[0], at[1] - press.last[1]];
        match &mut press.drag {
            Drag::Orbit(around) => self.camera.orbit(*around, -dx * 0.3, -dy * 0.3),
            Drag::Look => self.camera.turn(-dx * 0.2, -dy * 0.2),
            Drag::Pan(far) => {
                let pixel = 2. * *far * (self.camera.fov.to_radians() / 2.).tan() / size[1] as f32;
                let up = self.camera.up();
                self.camera.go(-dx * pixel, 0., 0.);
                for (eye, up) in self.camera.eye.iter_mut().zip(up) {
                    *eye += up * dy * pixel;
                }
            }
            Drag::Handle {
                handle, start, now, ..
            } => {
                let step = e.modifiers.control;
                *now = gizmo::drag(*handle, &self.camera, size, start, press.from, at, step);
            }
        }
        press.last = at;
        self.press = Some(press);
        self.redraw(cx);
    }

    fn up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(press) = self.press.take() else {
            return;
        };
        match press.drag {
            Drag::Handle {
                handle, item, now, ..
            } => {
                if press.moved
                    && let Some(pick) = self.selected.clone()
                {
                    self.settling = Some((item, now));
                    let turned = matches!(handle, Handle::Turn | Handle::Scale);
                    self.edit(&move_op(&pick, &now, turned), cx);
                }
            }
            _ if !press.moved && e.button == MouseButton::Left => self.click(press.from, cx),
            _ => {}
        }
        self.redraw(cx);
    }

    fn click(&mut self, at: [f32; 2], cx: &mut Context<Self>) {
        let Some((frame, [x, y])) = self.in_frame(at) else {
            return;
        };
        let (item, place) = (frame.item_at(x, y), frame.place_at(x, y));
        if let Some(model) = self.placing.clone() {
            match place {
                Some(place) => self.place(model, place, cx),
                None => notifications::info(cx, "Click on the map to place it there."),
            }
            return;
        }
        let Some(scene) = self.scene(cx) else { return };
        // The map itself is not something to move.
        let pick = item
            .and_then(|i| scene.items.get(i))
            .filter(|i| !matches!(i.layer, Layer::World | Layer::Sky))
            .map(|i| Pick::of(&scene, i.target));
        self.select(pick, cx);
    }

    fn wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let lines = match e.delta {
            ScrollDelta::Lines(d) => d.y,
            ScrollDelta::Pixels(d) => f32::from(d.y) / 40.,
        };
        let to = self.pivot(self.at(e.position));
        // Nearer to what is under the mouse, never through it.
        let part = 1. - 0.88f32.powf(lines);
        for (eye, to) in self.camera.eye.iter_mut().zip(to) {
            *eye += (to - *eye) * part;
        }
        cx.stop_propagation();
        self.redraw(cx);
    }

    fn key_down(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let m = &e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        if m.alt || m.platform {
            return;
        }
        if m.control {
            let map = self.map.clone();
            let done = match key {
                "z" if !m.shift => map.update(cx, |m, cx| m.undo(cx)),
                "y" | "z" => map.update(cx, |m, cx| m.redo(cx)),
                "d" => {
                    self.duplicate(cx);
                    Ok(String::new())
                }
                _ => return,
            };
            if let Err(e) = done {
                notifications::info(cx, e);
            }
            return cx.stop_propagation();
        }
        self.fast = m.shift;
        match key {
            "1" => self.set_tool(Tool::Select, cx),
            "2" => self.set_tool(Tool::Move, cx),
            "3" => self.set_tool(Tool::Turn, cx),
            "4" => self.set_tool(Tool::Scale, cx),
            "f" => self.frame_selected(cx),
            "delete" => self.delete(cx),
            "escape" => {
                // A drag is taken back first, then the model to place, then the selection.
                if self.press.take().is_none() && self.placing.take().is_none() {
                    self.selected = None;
                }
                self.redraw(cx);
            }
            "w" | "a" | "s" | "d" | "q" | "e" | "up" | "down" | "left" | "right" => {
                self.keys.insert(key.to_owned());
                self.fly(cx);
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn key_up(&mut self, e: &KeyUpEvent) {
        self.fast = e.keystroke.modifiers.shift;
        self.keys.remove(e.keystroke.key.as_str());
    }

    /// Moves the camera until no key is held.
    fn fly(&mut self, cx: &mut Context<Self>) {
        if self.flying {
            return;
        }
        self.flying = true;
        cx.spawn(async move |this, cx| {
            let mut last = Instant::now();
            loop {
                cx.background_executor().timer(TICK).await;
                let now = Instant::now();
                let t = (now - last).as_secs_f32().min(0.1);
                last = now;
                let go = this.update(cx, |this, cx| {
                    if this.keys.is_empty() {
                        this.flying = false;
                        return false;
                    }
                    let held = |more: &str, less: &str| {
                        let on = |k: &str| this.keys.contains(k) as i32 as f32;
                        on(more) - on(less)
                    };
                    let speed = match configuration::get_f64(cx, "mapEditor.moveSpeed") as f32 {
                        s if s > 0. => s,
                        _ => 40.,
                    };
                    let far = t * speed * if this.fast { 4. } else { 1. };
                    let (right, up, forward) = (held("d", "a"), held("e", "q"), held("w", "s"));
                    let (yaw, pitch) = (held("left", "right"), held("up", "down"));
                    this.camera.go(right * far, up * far, forward * far);
                    this.camera.turn(yaw * t * 90., pitch * t * 90.);
                    this.redraw(cx);
                    true
                });
                if !matches!(go, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    // ── Drawing ──────────────────────────────────────────────────────────────

    /// Something it shows changed.
    pub fn redraw(&mut self, cx: &mut Context<Self>) {
        self.stale = true;
        self.changed = Instant::now();
        self.draw(cx);
        cx.notify();
    }

    fn view(&self, full: bool, cx: &App) -> View {
        let side = self.size().map(|v| v as f32 * self.scale);
        let part = if full { 1. } else { 0.5 };
        let mut moved = HashMap::new();
        if let Some((item, m)) = self.settling {
            moved.insert(item, m);
        }
        let mut active = self.hover;
        if let Some(Press {
            drag: Drag::Handle {
                handle, item, now, ..
            },
            ..
        }) = &self.press
        {
            moved.insert(*item, *now);
            active = Some(*handle);
        }
        let mut lines = self
            .gizmo(cx)
            .map(|(g, ..)| g.lines(active))
            .unwrap_or_default();
        for l in &mut lines {
            l.width = (l.width * self.scale * part).max(1.);
        }
        View {
            camera: self.camera,
            size: side.map(|v| ((v * part) as usize).clamp(1, 4096)),
            background: BACKGROUND,
            hidden: self.hidden.clone(),
            selected: self.target(cx),
            outline: OUTLINE,
            moved,
            lines,
        }
    }

    /// Draws while there is something new to draw: small at first, in full when it has been still for a while.
    fn draw(&mut self, cx: &mut Context<Self>) {
        if self.drawing || self.bounds.get().is_none() || (!self.stale && self.full) {
            return;
        }
        let Some(scene) = self.scene(cx) else { return };
        let first = self.image.is_none();
        let full = first || (!self.stale && self.changed.elapsed() >= REST);
        self.drawing = true;
        if !self.stale && !full {
            let left = REST.saturating_sub(self.changed.elapsed());
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(left + Duration::from_millis(1))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.drawing = false;
                    this.draw(cx);
                });
            })
            .detach();
            return;
        }
        self.stale = false;
        self.full = full;
        let view = self.view(full, cx);
        let drawn = cx.background_executor().spawn(async move {
            let mut frame = render::draw(&scene, &view);
            let bgra = std::mem::take(&mut frame.bgra);
            let [w, h] = frame.size;
            let image = image::RgbaImage::from_raw(w as u32, h as u32, bgra)
                .map(|i| Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(i)])));
            (frame, image)
        });
        cx.spawn(async move |this, cx| {
            let (frame, image) = drawn.await;
            let _ = this.update(cx, |this, cx| {
                this.drawing = false;
                this.frame = Some(frame);
                if let Some(old) = std::mem::replace(&mut this.image, image) {
                    cx.drop_image(old, None);
                }
                this.draw(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The names of the points in sight, the nearest first.
    fn labels(&self, cx: &App) -> Vec<(String, [f32; 2], bool)> {
        let Some(scene) = self.scene(cx) else {
            return Vec::new();
        };
        if self.hidden.contains(&Layer::Points) {
            return Vec::new();
        }
        let size = self.size();
        let selected = self.target(cx);
        let mut out: Vec<_> = scene
            .items
            .iter()
            .filter_map(|i| {
                let Target::Point(p) = i.target else {
                    return None;
                };
                let mut at = position_of(&i.matrix);
                at[1] += 2.5;
                let [x, y, far] = self.camera.project(at, size)?;
                let seen = x > 0. && y > 0. && x < size[0] as f32 && y < size[1] as f32;
                let on = selected == Some(i.target);
                (seen && (on || far < 160.))
                    .then(|| (far, scene.points[p].name.clone(), [x, y], on))
            })
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.truncate(LABELS);
        out.into_iter().map(|(_, n, at, on)| (n, at, on)).collect()
    }
}

impl Focusable for Viewport {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Viewport {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focus.is_focused(window) {
            self.keys.clear();
        }
        let fov = configuration::get_f64(cx, "mapEditor.fieldOfView") as f32;
        let scale = window.scale_factor();
        if (fov > 1. && fov != self.camera.fov) || scale != self.scale {
            if fov > 1. {
                self.camera.fov = fov;
            }
            self.scale = scale;
            cx.defer_in(window, |this, _, cx| this.redraw(cx));
        }
        let (bounds, weak) = (self.bounds.clone(), cx.entity().downgrade());
        let map = self.map.read(cx);
        let note = match (&map.problem, &map.scene) {
            (Some(p), _) => Some(p.clone()),
            (None, None) => Some("Reading the map…".into()),
            _ => None,
        };
        let labels = self.labels(cx);
        div()
            .id("map-view")
            .key_context("MapEditor")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e, _, cx| this.key_down(e, cx)))
            .on_key_up(cx.listener(|this, e, _, _| this.key_up(e)))
            .on_any_mouse_down(cx.listener(|this, e, window, cx| this.down(e, window, cx)))
            .on_mouse_move(cx.listener(|this, e, _, cx| this.moved(e, cx)))
            .map(|mut d| {
                for button in [MouseButton::Left, MouseButton::Right, MouseButton::Middle] {
                    d = d
                        .on_mouse_up(button, cx.listener(|this, e, _, cx| this.up(e, cx)))
                        .on_mouse_up_out(button, cx.listener(|this, e, _, cx| this.up(e, cx)));
                }
                d
            })
            .on_scroll(cx.listener(|this, e, _, cx| this.wheel(e, cx)))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(gpui_kit::rgb(
                (BACKGROUND[0] as u32) << 16 | (BACKGROUND[1] as u32) << 8 | BACKGROUND[2] as u32,
            ))
            .when(self.placing.is_some(), |d| d.cursor_crosshair())
            .child(
                canvas(
                    move |b, _, cx| {
                        if bounds.replace(Some(b)) != Some(b) {
                            cx.defer(move |cx| {
                                let _ = weak.update(cx, |this, cx| this.redraw(cx));
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(self.image.clone().map(|i| {
                img(i)
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .object_fit(ObjectFit::Fill)
            }))
            .children(labels.into_iter().map(|(name, [x, y], on)| {
                div()
                    .absolute()
                    .left(px(x + 6.))
                    .top(px(y - 8.))
                    .px(px(3.))
                    .rounded(px(2.))
                    .text_size(px(10.))
                    .bg(rgba(0x00000090))
                    .text_color(if on {
                        gpui_kit::rgb(0xffb030)
                    } else {
                        theme::foreground()
                    })
                    .child(name)
            }))
            .child(
                div()
                    .absolute()
                    .bottom(px(6.))
                    .left(px(8.))
                    .px(px(4.))
                    .rounded(px(3.))
                    .text_size(px(11.))
                    .bg(rgba(0x00000070))
                    .child(match &self.placing {
                        Some(model) => format!("Click on the map to place {model}. Esc stops."),
                        None => "Drag: go round · Right: look · Middle: slide · Wheel: nearer · W A S D Q E: fly".into(),
                    }),
            )
            .children(note.map(|n| {
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .p(px(24.))
                    .child(page::muted(n))
            }))
    }
}
