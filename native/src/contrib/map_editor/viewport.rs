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
    ParentElement, Pixels, Point, Render, RenderImage, ScrollDelta, ScrollEvent,
    StatefulInteractiveElement, Styled, StyledImage, Window, canvas, div, img,
    prelude::FluentBuilder, px, rgba,
};
use map_editor::{
    arrange::{self, Chance},
    gizmo::{self, Gizmo, Handle, Steps, Tool},
    matrix::{Matrix, Vec3, axes_of, compose, multiply, position_of},
    render::{self, Camera, Frame, Light, Line, Shading, View},
    scene::{Layer, Scene, Target},
};

use super::{
    maps::Map,
    things::{Options, Pick, Pivot, Placing, Snap, Stroke},
};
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

enum Drag {
    Orbit(Vec3),
    Look,
    Pan(f32),
    /// A rectangle that selects.
    Box,
    Handle {
        handle: Handle,
        frame: gizmo::Frame,
        /// What is dragged, and where each was.
        things: Things,
        now: Vec<Matrix>,
    },
    Paint(String),
}

/// What the mouse does instead of selecting.
#[derive(Clone, PartialEq, Debug)]
pub enum Mode {
    Select,
    Place(Placing),
    Brush(String),
    /// The places measured between: up to two.
    Measure(Vec<Vec3>),
}

/// Things with their items and where they stand.
type Things = Vec<(Pick, usize, Matrix)>;

/// How high above the ground somebody's eyes are.
const EYES: f32 = 16.;

struct Press {
    drag: Drag,
    from: [f32; 2],
    last: [f32; 2],
    moved: bool,
}

pub struct Viewport {
    pub map: Entity<Map>,
    focus: FocusHandle,
    pub camera: Camera,
    framed: bool,
    pub tool: Tool,
    pub hidden: Vec<Layer>,
    /// Layers the mouse passes over.
    pub locked: Vec<Layer>,
    pub selected: Vec<Pick>,
    /// What an edit made, by model or name and place, to select once the scene has it.
    pub wanted: Vec<(String, Vec3)>,
    /// What is not drawn.
    pub unseen: Vec<Pick>,
    pub mode: Mode,
    pub options: Options,
    pub stroke: Option<Stroke>,
    pub chance: Chance,
    pub pivoting: Pivot,
    /// The handles go along the thing's own axes.
    pub local: bool,
    pub snap: Snap,
    pub grid: f32,
    pub angle: f32,
    pub shading: Shading,
    pub light: Light,
    /// On foot: the camera stays above the ground.
    pub walking: bool,
    /// The marks of actions and objectives.
    pub marks: bool,
    /// Where the mouse is over the map, and the way up there.
    under: Option<(Vec3, Vec3)>,
    ghost: Option<(String, Arc<map_editor::scene::Mesh>)>,
    press: Option<Press>,
    pub hover: Option<Handle>,
    /// Where dragged things were let go, until the scene has them there.
    pub settling: HashMap<usize, Matrix>,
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
                this.settling.clear();
            }
            this.frame_once(cx);
            // What is selected may be gone. A new thing is not in the scene yet.
            let m = map.read(cx);
            if let (true, Some(scene)) = (m.is_current(), &m.scene) {
                this.find_wanted(scene);
                this.selected.retain(|p| p.target(scene).is_some());
                this.unseen.retain(|p| p.target(scene).is_some());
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
            hidden: vec![Layer::Sky, Layer::Collision],
            locked: Vec::new(),
            selected: Vec::new(),
            wanted: Vec::new(),
            unseen: Vec::new(),
            mode: Mode::Select,
            options: Options::default(),
            stroke: None,
            chance: Chance(0x9E37_79B9_7F4A_7C15),
            pivoting: Pivot::Middle,
            local: false,
            snap: Snap::Off,
            grid: 4.,
            angle: 15.,
            shading: Shading::Textured,
            light: Light::Baked,
            walking: false,
            marks: true,
            under: None,
            ghost: None,
            press: None,
            hover: None,
            settling: HashMap::new(),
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

    pub fn scene(&self, cx: &App) -> Option<Arc<Scene>> {
        self.map.read(cx).scene.clone()
    }

    /// The view's size in points: what the mouse and the handles are measured in.
    pub fn size(&self) -> [usize; 2] {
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

    pub fn set_tool(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.tool = tool;
        self.set_mode(Mode::Select, cx);
    }

    pub fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            self.stroke = None;
        }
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
        let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
        for (_, i, _) in self.chosen(&scene) {
            let [low, high] = arrange::bounds(&scene, i);
            for k in 0..3 {
                min[k] = min[k].min(low[k] - 3.);
                max[k] = max[k].max(high[k] + 3.);
            }
        }
        if min[0] > max[0] {
            return self.frame_all(cx);
        }
        self.camera.frame(min, max);
        self.redraw(cx);
    }

    pub fn frame_all(&mut self, cx: &mut Context<Self>) {
        let Some(scene) = self.scene(cx) else { return };
        self.camera.frame(scene.min, scene.max);
        self.redraw(cx);
    }

    /// Looks at what it looks at from a side.
    pub fn look_from(&mut self, yaw: f32, pitch: f32, cx: &mut Context<Self>) {
        let [w, h] = self.size().map(|v| v as f32 / 2.);
        let around = self.around([w, h]);
        let by = [yaw - self.camera.yaw, pitch - self.camera.pitch];
        self.camera.orbit(around, by[0], by[1]);
        self.redraw(cx);
    }

    /// Goes to a place, looking the way it does.
    pub fn go_to(&mut self, x: f32, z: f32, cx: &mut Context<Self>) {
        (self.camera.eye[0], self.camera.eye[2]) = (x, z);
        self.redraw(cx);
    }

    pub fn walk(&mut self, on: bool, cx: &mut Context<Self>) {
        self.walking = on;
        if on {
            self.camera.pitch = 0.;
            self.stand(cx);
        }
        self.redraw(cx);
    }

    /// Puts the camera at the height of eyes over the ground under it.
    fn stand(&mut self, cx: &App) {
        let Some(scene) = self.scene(cx) else { return };
        let mut from = self.camera.eye;
        // A step up is taken, a wall is not.
        from[1] -= EYES - 8.;
        let below = scene.ground(from, &HashSet::new());
        let [x, _, z] = from;
        let ground = below.or_else(|| scene.ground([x, 1e5, z], &HashSet::new()));
        if let Some(g) = ground {
            self.camera.eye[1] = g.y + EYES;
        }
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
        let frame = gizmo::Frame::world(at);
        let kind = gizmo::Kind::Free;
        let g = Gizmo::new(Tool::Move, &self.camera, self.size(), frame, kind).expect("in sight");
        g.length()
    }

    // ── The mouse and the keys ───────────────────────────────────────────────

    fn gizmo(&self, cx: &App) -> Option<(Gizmo, gizmo::Frame, Things)> {
        if self.mode != Mode::Select {
            return None;
        }
        let scene = self.scene(cx)?;
        let mut things = self.chosen(&scene);
        if let Some(Press {
            drag: Drag::Handle { now, .. },
            ..
        }) = &self.press
        {
            for ((_, _, m), now) in things.iter_mut().zip(now) {
                *m = *now;
            }
        }
        let at = self.pivot(&things)?;
        let kind = Self::kind(&things);
        let mut frame = gizmo::Frame::world(at);
        // A stretch is along what is stretched.
        if things.len() == 1
            && kind == gizmo::Kind::Free
            && (self.local || self.tool == Tool::Scale)
        {
            frame.axes = axes_of(&things[0].2);
        }
        let g = Gizmo::new(self.tool, &self.camera, self.size(), frame, kind)?;
        Some((g, frame, things))
    }

    /// What the camera goes round: what is under the mouse, else a place ahead.
    fn around(&self, at: [f32; 2]) -> Vec3 {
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
            MouseButton::Left if e.modifiers.alt => Drag::Orbit(self.around(at)),
            MouseButton::Left if let Mode::Brush(model) = &self.mode => {
                let model = model.clone();
                self.start_stroke(&model, cx);
                self.brush(&model, at, e.modifiers.control, cx);
                Drag::Paint(model)
            }
            MouseButton::Left => {
                let hit = self.gizmo(cx).and_then(|(g, frame, things)| {
                    let handle = g.hit(&self.camera, self.size(), at[0], at[1])?;
                    let now = things.iter().map(|t| t.2).collect();
                    Some(Drag::Handle {
                        handle,
                        frame,
                        things,
                        now,
                    })
                });
                hit.unwrap_or_else(|| match e.modifiers.shift && self.mode == Mode::Select {
                    true => Drag::Box,
                    false => Drag::Orbit(self.around(at)),
                })
            }
            MouseButton::Right => Drag::Look,
            MouseButton::Middle => Drag::Pan(self.far(self.around(at))),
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
            let under = match self.mode {
                Mode::Select => None,
                _ => self.under_mouse(at, cx),
            };
            if hover != self.hover || under != self.under {
                self.hover = hover;
                self.under = under;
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
            Drag::Box => {}
            Drag::Paint(model) => {
                let model = model.clone();
                self.brush(&model, at, e.modifiers.control, cx);
            }
            Drag::Handle {
                handle,
                frame,
                things,
                now,
            } => {
                *now = self.dragged(
                    *handle,
                    frame,
                    things,
                    press.from,
                    at,
                    e.modifiers.control,
                    cx,
                );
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
            Drag::Handle { things, now, .. } => {
                if press.moved {
                    let things = things.into_iter().zip(now).map(|((p, i, _), m)| (p, i, m));
                    self.put("Move", things.collect(), cx);
                }
            }
            Drag::Box if press.moved => self.select_in(press.from, press.last, cx),
            Drag::Paint(model) => self.end_stroke(&model, cx),
            _ if !press.moved && e.button == MouseButton::Left => {
                self.click(press.from, e.modifiers.shift || e.modifiers.control, cx)
            }
            _ => {}
        }
        self.redraw(cx);
    }

    /// Where the dragged things go for the mouse at `at`.
    #[allow(clippy::too_many_arguments)]
    fn dragged(
        &self,
        handle: Handle,
        frame: &gizmo::Frame,
        things: &[(Pick, usize, Matrix)],
        from: [f32; 2],
        at: [f32; 2],
        other: bool,
        cx: &App,
    ) -> Vec<Matrix> {
        let size = self.size();
        // Ctrl turns the steps on, or off when they are on.
        let steps = match (self.snap == Snap::Grid) != other {
            true => Steps {
                grid: self.grid,
                angle: self.angle,
            },
            false => Steps::default(),
        };
        let mut by = gizmo::drag(handle, &self.camera, size, frame, from, at, steps);
        let moves = matches!(handle, Handle::Axis(_) | Handle::Ground);
        let Some(scene) = self.scene(cx) else {
            return things.iter().map(|t| t.2).collect();
        };
        let skip: HashSet<usize> = things.iter().map(|t| t.1).collect();
        if moves && self.snap == Snap::Corner {
            let corner = scene
                .items
                .iter()
                .enumerate()
                .filter(|(i, item)| {
                    let hidden = self.hidden.contains(&item.layer) || item.layer == Layer::Points;
                    !hidden && !skip.contains(i)
                })
                .filter_map(|(i, _)| arrange::corner_at(&scene, i, &self.camera, size, at, 24.))
                .min_by(|a, b| self.far(*a).total_cmp(&self.far(*b)));
            if let Some(corner) = corner {
                let to = std::array::from_fn(|k| corner[k] - frame.at[k]);
                by = compose(to, 0., 1.);
                if let Handle::Axis(i) = handle {
                    let far = map_editor::scene::dot(to, frame.axes[i]);
                    by = compose(frame.axes[i].map(|v| v * far), 0., 1.);
                }
            }
        }
        let mut now: Vec<Matrix> = things
            .iter()
            .map(|(_, _, m)| self.changed_by(&by, frame.at, m))
            .collect();
        if moves && self.snap == Snap::Surface && handle != Handle::Axis(1) {
            for ((pick, i, start), m) in things.iter().zip(&mut now) {
                if matches!(pick, Pick::Point(_)) {
                    continue;
                }
                let [low, high] = arrange::bounds(&scene, *i);
                let top = high[1].max(low[1] + 1.) + 40.;
                if let Some(g) = scene.ground([m[12], top, m[14]], &skip) {
                    m[13] = g.y + start[13] - low[1];
                }
            }
        }
        now
    }

    /// The place under the mouse and the way up there.
    fn under_mouse(&self, at: [f32; 2], cx: &App) -> Option<(Vec3, Vec3)> {
        let (frame, [x, y]) = self.in_frame(at)?;
        let place = frame.place_at(x, y)?;
        let from = [place[0], place[1] + 0.5, place[2]];
        let ground = self.scene(cx)?.ground(from, &HashSet::new());
        let near = ground.filter(|g| (g.y - place[1]).abs() < 1.);
        Some((place, near.map_or([0., 1., 0.], |g| g.normal)))
    }

    fn brush(&mut self, model: &str, at: [f32; 2], other: bool, cx: &mut Context<Self>) {
        self.under = self.under_mouse(at, cx);
        if let Some((place, _)) = self.under {
            let erase = self.options.erase != other;
            self.paint(model, place, erase, cx);
        }
    }

    fn click(&mut self, at: [f32; 2], more: bool, cx: &mut Context<Self>) {
        let Some((frame, [x, y])) = self.in_frame(at) else {
            return;
        };
        let (item, place) = (frame.item_at(x, y), frame.place_at(x, y));
        match self.mode.clone() {
            Mode::Select => {}
            Mode::Brush(_) => return,
            Mode::Place(what) => {
                match self.under_mouse(at, cx) {
                    Some((place, normal)) => self.place(what, place, normal, cx),
                    None => notifications::info(cx, "Click on the map to place it there."),
                }
                return;
            }
            Mode::Measure(mut places) => {
                if let Some(place) = place {
                    if places.len() > 1 {
                        places.clear();
                    }
                    places.push(place);
                    self.mode = Mode::Measure(places);
                }
                return;
            }
        }
        let Some(scene) = self.scene(cx) else { return };
        let pick = item
            .and_then(|i| scene.items.get(i))
            .filter(|i| self.can_pick(i.layer))
            .and_then(|i| Pick::of(&scene, i.target));
        match (pick, more) {
            (Some(pick), true) => self.toggle(pick, cx),
            (None, true) => {}
            (pick, false) => self.select(pick.into_iter().collect(), cx),
        }
    }

    fn wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        let lines = match e.delta {
            ScrollDelta::Lines(d) => d.y,
            ScrollDelta::Pixels(d) => f32::from(d.y) / 40.,
        };
        let to = self.around(self.at(e.position));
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
        if m.alt && key == "h" {
            self.show_all(cx);
            return cx.stop_propagation();
        }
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
                "c" => {
                    self.copy(cx);
                    Ok(String::new())
                }
                "v" => {
                    self.paste(cx);
                    Ok(String::new())
                }
                "a" if m.shift => {
                    self.select_same(cx);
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
            "1" | "v" => self.set_tool(Tool::Select, cx),
            "2" | "g" => self.set_tool(Tool::Move, cx),
            "3" | "r" => self.set_tool(Tool::Turn, cx),
            "4" | "t" => self.set_tool(Tool::Scale, cx),
            "m" => self.set_mode(Mode::Measure(Vec::new()), cx),
            "f" if m.shift => self.walk(!self.walking, cx),
            "f" => self.frame_selected(cx),
            "home" => self.frame_all(cx),
            "end" => self.drop_down(cx),
            "h" if m.shift => self.isolate(cx),
            "h" => self.hide(cx),
            "z" => {
                let all = Shading::ALL.map(|s| s.0);
                let i = all.iter().position(|s| *s == self.shading).unwrap_or(0);
                self.shading = all[(i + 1) % all.len()];
                self.redraw(cx);
            }
            "delete" | "x" => self.delete(cx),
            "escape" => {
                // A drag is taken back first, then the walk, then what the mouse does, then the selection.
                if self.press.take().is_some() {
                    self.stroke = None;
                } else if self.walking {
                    self.walking = false;
                } else if self.mode != Mode::Select {
                    self.mode = Mode::Select;
                } else {
                    self.selected.clear();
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
                    let speed = if this.walking { 45. } else { speed };
                    let far = t * speed * if this.fast { 4. } else { 1. };
                    let (right, up, forward) = (held("d", "a"), held("e", "q"), held("w", "s"));
                    let (yaw, pitch) = (held("left", "right"), held("up", "down"));
                    if this.walking {
                        let level = Camera {
                            pitch: 0.,
                            ..this.camera
                        };
                        let mut next = level;
                        next.go(right * far, 0., forward * far);
                        this.camera.eye = next.eye;
                        this.stand(cx);
                    } else {
                        this.camera.go(right * far, up * far, forward * far);
                    }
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
        let mut moved = self.settling.clone();
        let mut active = self.hover;
        if let Some(Press {
            drag:
                Drag::Handle {
                    handle,
                    things,
                    now,
                    ..
                },
            ..
        }) = &self.press
        {
            moved.extend(things.iter().zip(now).map(|(t, m)| (t.1, *m)));
            active = Some(*handle);
        }
        let mut lines = self
            .gizmo(cx)
            .map(|(g, ..)| g.lines(active))
            .unwrap_or_default();
        lines.extend(self.mode_lines());
        for l in &mut lines {
            l.width = (l.width * self.scale * part).max(1.);
        }
        let scene = self.scene(cx);
        let targets = |s: &Arc<Scene>| -> Vec<Target> {
            self.selected.iter().filter_map(|p| p.target(s)).collect()
        };
        View {
            camera: self.camera,
            size: side.map(|v| ((v * part) as usize).clamp(1, 4096)),
            background: BACKGROUND,
            hidden: self.hidden.clone(),
            unseen: scene
                .as_ref()
                .map(|s| self.unseen_items(s))
                .unwrap_or_default(),
            shading: self.shading,
            light: self.light,
            edges: false,
            selected: scene.as_ref().map(targets).unwrap_or_default(),
            outline: OUTLINE,
            moved,
            lines,
            extra: self.ghosts(),
        }
    }

    /// The brush's ring and the measured line.
    fn mode_lines(&self) -> Vec<Line> {
        let line = |from, to, color| Line {
            from,
            to,
            color,
            width: 2.,
            on_top: true,
        };
        match (&self.mode, self.under) {
            (Mode::Brush(_), Some((at, _))) => {
                let on = |i: usize| {
                    let a = i as f32 / 40. * std::f32::consts::TAU;
                    let r = self.options.brush.radius;
                    [at[0] + r * a.cos(), at[1] + 0.5, at[2] + r * a.sin()]
                };
                let color = if self.options.erase {
                    [0xE5, 0x4B, 0x4B]
                } else {
                    [0x6C, 0xC2, 0x4A]
                };
                (0..40).map(|i| line(on(i), on(i + 1), color)).collect()
            }
            (Mode::Measure(places), under) => {
                let to = places.get(1).copied().or(under.map(|u| u.0));
                match (places.first(), to) {
                    (Some(from), Some(to)) => vec![line(*from, to, OUTLINE)],
                    _ => Vec::new(),
                }
            }
            _ => Vec::new(),
        }
    }

    /// What is about to be placed, and what the brush has painted.
    fn ghosts(&self) -> Vec<(Arc<map_editor::scene::Mesh>, Matrix)> {
        let model = match &self.mode {
            Mode::Place(Placing::Model(m)) | Mode::Brush(m) => m,
            _ => return Vec::new(),
        };
        let Some((_, mesh)) = self.ghost.as_ref().filter(|(m, _)| m == model) else {
            return Vec::new();
        };
        let painted = self
            .stroke
            .iter()
            .flat_map(|s| &s.new)
            .map(|m| (mesh.clone(), *m));
        let mut out: Vec<_> = painted.collect();
        if let (Mode::Place(_), Some((at, normal)), None) = (&self.mode, self.under, &self.press) {
            let o = self.options;
            let mut m = compose([0.; 3], o.yaw, o.scale[0]);
            if o.lean {
                m = multiply(&arrange::lean(normal), &m);
            }
            m[12..15].copy_from_slice(&at);
            out.push((mesh.clone(), m));
        }
        out
    }

    /// Has the mesh of the model about to be placed ready.
    fn ready_ghost(&mut self, cx: &App) {
        let model = match &self.mode {
            Mode::Place(Placing::Model(m)) | Mode::Brush(m) => m,
            _ => return,
        };
        if self.ghost.as_ref().is_some_and(|(m, _)| m == model) {
            return;
        }
        let map = self.map.read(cx);
        let p = &map.session.package;
        let mesh = p.resolve(model).zip(map.scene.as_ref());
        self.ghost = mesh
            .and_then(|(m, s)| s.mesh(p, m))
            .map(|mesh| (model.clone(), mesh));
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
        self.ready_ghost(cx);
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
                let name = &scene.points[p].name;
                let on = self
                    .selected
                    .iter()
                    .any(|s| matches!(s, Pick::Point(n) if n == name));
                (seen && (on || far < 160.)).then(|| (far, name.clone(), [x, y], on))
            })
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.truncate(LABELS);
        out.into_iter().map(|(_, n, at, on)| (n, at, on)).collect()
    }
}

/// What a mark stands for.
enum Mark {
    Action(usize),
    Objective,
}

/// A mark was clicked: the page shows what it is of.
pub enum Go {
    Action(usize),
    Mission,
}

impl gpui_kit::EventEmitter<Go> for Viewport {}

impl Viewport {
    /// What is under the mouse's keys now.
    fn hint(&self) -> String {
        let moved = match &self.press {
            Some(Press {
                drag:
                    Drag::Handle {
                        handle,
                        things,
                        now,
                        ..
                    },
                moved: true,
                ..
            }) => things
                .first()
                .zip(now.first())
                .map(|(t, m)| (handle, t.2, *m)),
            _ => None,
        };
        if let Some((handle, a, b)) = moved {
            let ([ax, ay, az, aw, sa], [bx, by, bz, bw, sb]) =
                (Self::numbers(&a), Self::numbers(&b));
            return match handle {
                Handle::Turn(1) => format!(
                    "Turned by {:.1} degrees",
                    (bw - aw + 540.).rem_euclid(360.) - 180.
                ),
                Handle::Turn(_) => "Turned".into(),
                Handle::Scale => format!("{:.2} times as large", sb / sa.max(1e-6)),
                Handle::Stretch(_) => "Stretched".into(),
                _ => format!("Moved by {:.1}, {:.1}, {:.1}", bx - ax, by - ay, bz - az),
            };
        }
        match &self.mode {
            Mode::Place(Placing::Model(what) | Placing::Prefab(what)) => {
                format!("Click on the map to place {what}. Esc stops.")
            }
            Mode::Brush(what) => format!("Drag to paint {what}; Ctrl erases. Esc stops."),
            Mode::Measure(places) => {
                let to = places.get(1).copied().or(self.under.map(|u| u.0));
                match (places.first(), to) {
                    (Some(a), Some(b)) => {
                        let (units, metres) = arrange::distance(*a, b);
                        format!("{units:.1} units, about {metres:.1} m")
                    }
                    _ => "Click two places to measure between them. Esc stops.".into(),
                }
            }
            Mode::Select if self.walking => {
                "W A S D: walk · Shift: run · Right drag: look · Esc: stop".into()
            }
            Mode::Select => {
                "Drag: go round · Shift+drag: select · Right: look · Middle: slide · W A S D Q E: fly".into()
            }
        }
    }

    /// The marks of actions and objectives in sight: a colour, a place, a label and what it stands for.
    fn mark_labels(&self, cx: &App) -> Vec<(u32, [f32; 2], String, Mark)> {
        let map = self.map.read(cx);
        let (Some(notes), true) = (&map.notes, self.marks) else {
            return Vec::new();
        };
        let size = self.size();
        let on_screen = |p: Vec3| {
            let [x, y, far] = self.camera.project(p, size)?;
            let seen = x > 0. && y > 0. && x < size[0] as f32 && y < size[1] as f32;
            (seen && far < 1500.).then_some([x, y])
        };
        let mut out: Vec<_> = notes
            .action_marks
            .iter()
            .filter_map(|(kind, label, at, row)| {
                Some((
                    kind.color(),
                    on_screen(*at)?,
                    label.clone(),
                    Mark::Action(*row),
                ))
            })
            .take(LABELS)
            .collect();
        for (o, y) in &notes.objectives {
            if let Some(at) = on_screen([o.x, y + 12., o.z]) {
                out.push((o.color, at, o.label.clone(), Mark::Objective));
            }
        }
        out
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
            .when(self.mode != Mode::Select, |d| d.cursor_crosshair())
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
                    .child(self.hint()),
            )
            .children(match &self.press {
                Some(Press {
                    drag: Drag::Box,
                    from,
                    last,
                    moved: true,
                }) => Some(
                    div()
                        .absolute()
                        .left(px(from[0].min(last[0])))
                        .top(px(from[1].min(last[1])))
                        .w(px((from[0] - last[0]).abs()))
                        .h(px((from[1] - last[1]).abs()))
                        .border_1()
                        .border_color(theme::focus_border())
                        .bg(rgba(0x3e8bff30)),
                ),
                _ => None,
            })
            .children(self.mark_labels(cx).into_iter().map(|m| {
                let (color, [x, y], label, go) = m;
                let weak = cx.entity().downgrade();
                div()
                    .id((
                        "map-mark",
                        x.to_bits() as usize ^ (y.to_bits() as usize) << 32,
                    ))
                    .absolute()
                    .left(px(x - 7.))
                    .top(px(y - 14.))
                    .size(px(14.))
                    .rounded_full()
                    .border_2()
                    .border_color(rgba(0x000000b0))
                    .bg(gpui_kit::rgb(color))
                    .cursor_pointer()
                    .tooltip(move |window, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(label.clone()).build(window, cx)
                    })
                    .on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |_, cx| match &go {
                            Mark::Action(row) => cx.emit(Go::Action(*row)),
                            Mark::Objective => cx.emit(Go::Mission),
                        });
                    })
            }))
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
