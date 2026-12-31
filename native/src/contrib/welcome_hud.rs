//! What the Welcome banner shows: the FatalityGaming page's animated HUD (the dragon in its radar, the title panel,
//! diagnostics and a spectrum), drawn from shapes at whatever size it is asked for instead of played from a GIF.
//! Everything is placed on a 1920x1080 sheet and scaled. The first [`LOOP`] seconds are the intro; everything that
//! still moves after it repeats every [`LOOP`] seconds, so the time can go round there without a jump.

use std::f32::consts::{PI, TAU};

use resvg::tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, IntRect, IntSize, LinearGradient, Paint, Path,
    PathBuilder, Pixmap, PixmapPaint, Point, PremultipliedColorU8, Rect, Shader, SpreadMode,
    Stroke, StrokeDash, SweepGradient, Transform,
};
use ttf_parser::{Face, OutlineBuilder};

/// The sheet everything is placed on.
const SHEET: (f32, f32) = (1920., 1080.);
/// The intro's length, and then the loop's, in seconds.
pub const LOOP: f32 = 6.;

/// The radar's middle, and the dragon's.
const CX: f32 = 610.;
const CY: f32 = 540.;

const CYAN: u32 = 0x76dff5;
const LINE: u32 = 0x3fb4cf;
const DIM: u32 = 0x4b8fae;
const DEEP: u32 = 0x1c6690;
const WHITE: u32 = 0xf1fdff;

static MICHROMA: &[u8] = include_bytes!("../../assets/fonts/Michroma-Regular.ttf");
/// The dragon as a mask: white where it is.
static EMBLEM: &[u8] = include_bytes!("../../assets/fatality-emblem.png");

/// A colour for the pixmap. Its red and blue are swapped: the picture is made in GPUI's BGRA order from the start.
fn color(rgb: u32, alpha: f32) -> Color {
    let [_, r, g, b] = rgb.to_be_bytes();
    let part = |c: u8| f32::from(c) / 255.;
    Color::from_rgba(part(b), part(g), part(r), alpha.clamp(0., 1.)).unwrap_or(Color::TRANSPARENT)
}

fn paint(rgb: u32, alpha: f32) -> Paint<'static> {
    Paint {
        shader: Shader::SolidColor(color(rgb, alpha)),
        ..Default::default()
    }
}

/// How far `t` is from `start` to `start + length`, 0 to 1, slowing down at the end.
fn ease(t: f32, start: f32, length: f32) -> f32 {
    let p = ((t - start) / length).clamp(0., 1.);
    1. - (1. - p).powi(3)
}

/// A number that looks random but is the same for the same seed.
fn noise(seed: u32) -> u32 {
    let mut x = seed.wrapping_mul(0x9e37_79b9) ^ 0x5bd1_e995;
    x ^= x >> 15;
    x = x.wrapping_mul(0x85eb_ca6b);
    x ^= x >> 13;
    x = x.wrapping_mul(0xc2b2_ae35);
    x ^ (x >> 16)
}

/// Glyph outlines, added to a path where the pen is.
struct Pen {
    path: PathBuilder,
    x: f32,
    y: f32,
    scale: f32,
}

impl Pen {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.y - y * self.scale)
    }
}

impl OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        self.path.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

/// Text as a path from (0, 0) on its baseline, and how wide it is.
#[derive(Default)]
struct Text {
    path: Option<Path>,
    width: f32,
}

struct Font {
    face: Face<'static>,
    /// Space added after each letter, as a part of the size.
    tracking: f32,
}

impl Font {
    fn text(&self, text: &str, size: f32) -> Text {
        let mut pen = Pen {
            path: PathBuilder::new(),
            x: 0.,
            y: 0.,
            scale: size / f32::from(self.face.units_per_em()),
        };
        for c in text.chars() {
            let glyph = self.face.glyph_index(c).unwrap_or_default();
            self.face.outline_glyph(glyph, &mut pen);
            let advance = f32::from(self.face.glyph_hor_advance(glyph).unwrap_or(0));
            pen.x += advance * pen.scale + self.tracking * size;
        }
        Text {
            width: pen.x - self.tracking * size,
            path: pen.path.finish(),
        }
    }
}

/// The app's code font where Windows keeps it; the title's font where it is missing.
fn mono() -> Option<Face<'static>> {
    static BYTES: std::sync::OnceLock<Option<Vec<u8>>> = std::sync::OnceLock::new();
    let bytes = BYTES.get_or_init(|| {
        let windows = std::env::var_os("WINDIR")?;
        std::fs::read(std::path::Path::new(&windows).join("Fonts/consola.ttf")).ok()
    });
    Face::parse(bytes.as_deref()?, 0).ok()
}

/// A picture being drawn, in the sheet's coordinates.
struct Canvas {
    pixels: Pixmap,
    scale: Transform,
}

impl Canvas {
    fn new((width, height): (u32, u32)) -> Option<Self> {
        Some(Self {
            pixels: Pixmap::new(width, height)?,
            scale: Transform::from_scale(width as f32 / SHEET.0, height as f32 / SHEET.1),
        })
    }

    fn fill(&mut self, path: &Path, rgb: u32, alpha: f32, place: Transform) {
        if alpha > 0. {
            self.pixels.fill_path(
                path,
                &paint(rgb, alpha),
                FillRule::Winding,
                self.scale.pre_concat(place),
                None,
            );
        }
    }

    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, rgb: u32, alpha: f32) {
        if let Some(rect) = Rect::from_xywh(x, y, w, h) {
            self.pixels
                .fill_rect(rect, &paint(rgb, alpha), self.scale, None);
        }
    }

    fn stroke(&mut self, path: &Path, stroke: &Stroke, rgb: u32, alpha: f32, place: Transform) {
        if alpha > 0. {
            self.pixels.stroke_path(
                path,
                &paint(rgb, alpha),
                stroke,
                self.scale.pre_concat(place),
                None,
            );
        }
    }

    fn line(&mut self, path: &Path, width: f32, rgb: u32, alpha: f32) {
        self.stroke(path, &solid(width), rgb, alpha, Transform::identity());
    }

    /// A line that glows: wider, fainter ones under it.
    fn glow(&mut self, path: &Path, width: f32, rgb: u32, alpha: f32, place: Transform) {
        for (more, part) in [(14., 0.07), (7., 0.16), (0., 1.)] {
            self.stroke(path, &solid(width + more), rgb, alpha * part, place);
        }
    }

    fn dot(&mut self, x: f32, y: f32, radius: f32, rgb: u32, alpha: f32) {
        for (more, part) in [(2.6, 0.1), (1.7, 0.2), (1., 1.)] {
            if let Some(path) = PathBuilder::from_circle(x, y, radius * more) {
                self.fill(&path, rgb, alpha * part, Transform::identity());
            }
        }
    }

    fn text(&mut self, text: &Text, x: f32, y: f32, rgb: u32, alpha: f32) {
        if let Some(path) = &text.path {
            self.fill(path, rgb, alpha, Transform::from_translate(x, y));
        }
    }

    /// A layer over the picture.
    fn over(&mut self, layer: &Layer, alpha: f32) {
        self.pixels.draw_pixmap(
            layer.x,
            layer.y,
            layer.pixels.as_ref(),
            &PixmapPaint {
                opacity: alpha,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }
}

/// A part of the picture drawn once: only as large as what is on it, as every pixel costs time in every frame.
struct Layer {
    pixels: Pixmap,
    x: i32,
    y: i32,
}

impl Layer {
    /// What `canvas` has between the sheet's (`left`, `top`) and (`right`, `bottom`).
    fn cut(canvas: &Canvas, left: f32, top: f32, right: f32, bottom: f32) -> Option<Self> {
        let (sx, sy) = (canvas.scale.sx, canvas.scale.sy);
        let (x, y) = ((left * sx) as i32, (top * sy) as i32);
        let rect = IntRect::from_ltrb(
            x,
            y,
            ((right * sx).ceil() as i32).min(canvas.pixels.width() as i32),
            ((bottom * sy).ceil() as i32).min(canvas.pixels.height() as i32),
        )?;
        Some(Self {
            pixels: canvas.pixels.clone_rect(rect)?,
            x,
            y,
        })
    }
}

/// A dashed ring of the radar: its marks outlined once, then only turned.
struct Ring {
    marks: Path,
    rgb: u32,
    alpha: f32,
    /// Degrees a second. A loop turns it by whole marks.
    speed: f32,
    /// When it shows itself.
    start: f32,
}

impl Ring {
    fn all(resolution: f32) -> Option<Vec<Self>> {
        // (radius, marks, how much of its room a mark takes, width, colour, alpha, speed, start)
        [
            (320., 180., 0.45, 3., LINE, 0.55, 2., 0.35),
            (360., 36., 0.62, 2., LINE, 0.4, -5., 0.35),
            (390., 12., 0.7, 2., LINE, 0.5, 5., 0.35),
            (402., 60., 0.08, 15., 0x46b9da, 0.75, 5., 0.35),
            (480., 72., 0.06, 9., CYAN, 0.5, -10., 0.7),
        ]
        .into_iter()
        .map(|(radius, marks, filled, width, rgb, alpha, speed, start)| {
            let room = TAU * radius / marks;
            let dash = StrokeDash::new(vec![room * filled, room * (1. - filled)], 0.)?;
            let circle = PathBuilder::from_circle(CX, CY, radius)?.dash(&dash, resolution)?;
            Some(Self {
                marks: circle.stroke(&solid(width), resolution)?,
                rgb,
                alpha,
                speed,
                start,
            })
        })
        .collect()
    }
}

fn solid(width: f32) -> Stroke {
    Stroke {
        width,
        ..Default::default()
    }
}

fn polyline(points: &[(f32, f32)], closed: bool) -> Option<Path> {
    let mut path = PathBuilder::new();
    let (first, rest) = points.split_first()?;
    path.move_to(first.0, first.1);
    for p in rest {
        path.line_to(p.0, p.1);
    }
    if closed {
        path.close();
    }
    path.finish()
}

/// The part of a line of points from `start` to `end`, each 0 to 1 of its length.
fn part(points: &[(f32, f32)], start: f32, end: f32) -> Option<Path> {
    let length = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0).hypot(b.1 - a.1);
    let total: f32 = points.windows(2).map(|w| length(w[0], w[1])).sum();
    let (from, to) = (start.max(0.) * total, end.min(1.) * total);
    let mut path = PathBuilder::new();
    let mut walked = 0.;
    for w in points.windows(2) {
        let side = length(w[0], w[1]);
        let (a, b) = ((from - walked).max(0.), (to - walked).min(side));
        if a < b {
            let at = |d: f32| {
                let p = d / side;
                (
                    w[0].0 + (w[1].0 - w[0].0) * p,
                    w[0].1 + (w[1].1 - w[0].1) * p,
                )
            };
            if path.is_empty() {
                path.move_to(at(a).0, at(a).1);
            }
            path.line_to(at(b).0, at(b).1);
        }
        walked += side;
    }
    path.finish()
}

/// Where `degrees` (clockwise from the top) is on a circle round the radar's middle.
fn on_radar(radius: f32, degrees: f32) -> (f32, f32) {
    let (sin, cos) = degrees.to_radians().sin_cos();
    (CX + radius * sin, CY - radius * cos)
}

/// An arc round the radar's middle, `sweep` degrees clockwise from `start`.
fn arc(radius: f32, start: f32, sweep: f32) -> Option<Path> {
    let steps = (sweep.abs() / 3.).ceil().max(1.) as usize;
    let points: Vec<_> = (0..=steps)
        .map(|i| on_radar(radius, start + sweep * i as f32 / steps as f32))
        .collect();
    polyline(&points, false)
}

/// Turned round the radar's middle.
fn turned(degrees: f32) -> Transform {
    Transform::from_rotate_at(degrees, CX, CY)
}

/// The bubbles: (x, y, radius).
const BUBBLES: [(f32, f32, f32); 6] = [
    (260., 235., 30.),
    (1050., 185., 22.),
    (1600., 245., 26.),
    (330., 865., 40.),
    (980., 935., 18.),
    (1720., 865., 34.),
];

const BOOT: [(&str, f32); 5] = [
    ("> BOOT ........ OK", 0.25),
    ("> DRAGON_CORE . OK", 0.55),
    ("> NEURAL_LINK . SYNC", 0.85),
    ("> CRYPT ....... AES256", 1.15),
    ("> AUTH ........ GRANTED", 1.55),
];

const TICKER: &str = "FATALITY DEVELOPMENT  //  CODE DESIGNER STUDIO  //  SECURE CHANNEL  //  DRAGON_CORE v2.6  //  ALL SYSTEMS NOMINAL  //  ";

/// The circuit lines, and when each draws itself.
const TRACES: [(&[(f32, f32)], f32); 3] = [
    (&[(960., 330.), (1060., 230.), (1165., 230.)], 1.45),
    (
        &[(990., 755.), (990., 820.), (1050., 880.), (1130., 880.)],
        2.,
    ),
    (
        &[(205., 540.), (150., 540.), (110., 500.), (110., 380.)],
        1.3,
    ),
];

/// The banner at one size. What never moves is drawn once.
pub struct Scene {
    size: (u32, u32),
    wide: Font,
    title: Font,
    mono: Font,
    /// The grid and the frame.
    back: Pixmap,
    /// The dragon with its glow, on nothing.
    emblem: Layer,
    /// The title's panel, on nothing.
    panel: Layer,
    rings: Vec<Ring>,
    name: Text,
    /// The line along the bottom, over and over, and how far one of it goes, in pixels.
    ticker: Pixmap,
    ticker_step: f32,
}

impl Scene {
    pub fn new(size: (u32, u32)) -> Option<Self> {
        let michroma = Face::parse(MICHROMA, 0).ok()?;
        let mut scene = Self {
            size,
            wide: Font {
                face: michroma.clone(),
                tracking: 0.12,
            },
            title: Font {
                face: michroma.clone(),
                tracking: 0.,
            },
            mono: Font {
                face: mono().unwrap_or(michroma),
                tracking: 0.,
            },
            back: draw_back(size)?,
            emblem: emblem(size)?,
            panel: draw_panel(size)?,
            rings: Ring::all(size.0 as f32 / SHEET.0)?,
            name: Text::default(),
            ticker: Pixmap::new(1, 1)?,
            ticker_step: 0.,
        };
        scene.name = scene.title.text("FATALITY", 94.);
        scene.draw_ticker()?;
        Some(scene)
    }

    fn draw_ticker(&mut self) -> Option<()> {
        let scale = self.size.0 as f32 / SHEET.0;
        let once = self.mono.text(TICKER, 14.).width;
        // As often as it takes to fill the width wherever it is.
        let times = (SHEET.0 / once).ceil() as usize + 1;
        let text = self.mono.text(&TICKER.repeat(times), 14.);
        let mut strip = Pixmap::new(
            (text.width * scale).ceil() as u32 + 1,
            (20. * scale).ceil() as u32,
        )?;
        strip.fill_path(
            text.path.as_ref()?,
            &paint(DIM, 0.6),
            FillRule::Winding,
            Transform::from_scale(scale, scale).pre_translate(0., 14.),
            None,
        );
        self.ticker = strip;
        self.ticker_step = once * scale;
        Some(())
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// The picture `t` seconds in, in GPUI's BGRA order and opaque.
    pub fn draw(&self, t: f32) -> Option<Vec<u8>> {
        let mut c = Canvas {
            pixels: self.back.clone(),
            scale: Transform::from_scale(
                self.size.0 as f32 / SHEET.0,
                self.size.1 as f32 / SHEET.1,
            ),
        };
        self.draw_radar(&mut c, t);
        self.draw_bubbles(&mut c, t);
        let landed = ease(t, 0.25, 0.65);
        c.over(&self.emblem, landed);
        self.draw_lock(&mut c, t);
        self.draw_title(&mut c, t);
        self.draw_status(&mut c, t);
        self.draw_diagnostics(&mut c, t);
        self.draw_traces(&mut c, t);
        self.draw_loading(&mut c, t);
        self.draw_spectrum(&mut c, t);
        // The beam that starts it all.
        if t < 0.6 {
            let y = t / 0.6 * 1100.;
            c.rect(0., y - 14., SHEET.0, 28., CYAN, 0.12);
            c.rect(0., y - 2., SHEET.0, 4., WHITE, 0.9);
        }
        let mut pixels = c.pixels.take();
        glitch(&mut pixels, self.size, t);
        Some(pixels)
    }

    fn draw_radar(&self, c: &mut Canvas, t: f32) {
        let shown = ease(t, 0.35, 0.6);
        if shown <= 0. {
            return;
        }
        // The sweep: brightest at its front edge, two laps in a loop.
        const FAN: f32 = 56.;
        let mut fan = PathBuilder::new();
        fan.move_to(CX, CY);
        for i in 0..=14 {
            let (x, y) = on_radar(390., FAN * i as f32 / 14.);
            fan.line_to(x, y);
        }
        fan.close();
        // The gradient goes round from three o'clock; the fan starts at twelve, a quarter before it.
        let stops = [0., 0.25, 0.5, 0.75, 1.]
            .map(|p: f32| GradientStop::new(p * FAN / 360., color(0x2588bd, shown * 0.42 * p * p)))
            .to_vec();
        if let Some(fan) = fan.finish()
            && let Some(shader) = SweepGradient::new(
                Point::from_xy(CX, CY),
                0.,
                360.,
                stops,
                SpreadMode::Pad,
                turned(-90.),
            )
        {
            let paint = Paint {
                shader,
                ..Default::default()
            };
            let place = c.scale.pre_concat(turned(t * 120. - FAN));
            c.pixels
                .fill_path(&fan, &paint, FillRule::Winding, place, None);
        }
        let circle = |r: f32| PathBuilder::from_circle(CX, CY, r);
        for ring in &self.rings {
            let shown = ease(t, ring.start, 0.6);
            c.fill(
                &ring.marks,
                ring.rgb,
                ring.alpha * shown,
                turned(t * ring.speed),
            );
        }
        // Four bright arcs that draw themselves, then turn a quarter in a loop.
        let drawn = ease(t, 0.45, 0.8);
        if drawn > 0. {
            for i in 0..4 {
                if let Some(path) = arc(455., i as f32 * 90. - 45., 56. * drawn) {
                    c.glow(&path, 3.6, 0x5ad3e6, 0.9, turned(t * 15.));
                }
            }
        }
        // Two satellites, each a lap a loop, with a trail behind it.
        for (radius, speed, size, from) in [(455., 60., 6.5, 1.), (480., -60., 4.5, 1.2)] {
            let shown = ease(t, from, 0.3);
            if shown > 0. {
                let at = t * speed;
                if let Some(trail) = arc(radius, at, -32. * f32::signum(speed)) {
                    c.glow(&trail, 2.2, CYAN, 0.55 * shown, Transform::identity());
                }
                let (x, y) = on_radar(radius, at);
                c.dot(x, y, size, WHITE, shown);
            }
        }
        // Rings thrown out as the dragon lands.
        for (start, to, width) in [(0.9, 625., 10.), (1.08, 450., 5.)] {
            let p = ease(t, start, 0.7);
            if p > 0.
                && p < 1.
                && let Some(ring) = circle(235. + (to - 235.) * p)
            {
                let width = width * (1. - p) + 1.;
                c.glow(&ring, width, CYAN, 0.9 * (1. - p), Transform::identity());
            }
        }
    }

    fn draw_bubbles(&self, c: &mut Canvas, t: f32) {
        for (i, (x, y, r)) in BUBBLES.into_iter().enumerate() {
            let shown = ease(t, 1. + i as f32 * 0.08, 0.5);
            let y = y + 6. * (TAU * t / 3. + i as f32).sin();
            for (radius, alpha) in [(r, 0.4), (r * 0.75, 0.16), (r * 0.45, 0.12)] {
                if let Some(path) = PathBuilder::from_circle(x, y, radius * shown.max(0.01)) {
                    c.fill(&path, DEEP, alpha * shown, Transform::identity());
                    if radius == r {
                        c.line(&path, 1.8, LINE, 0.65 * shown);
                    }
                }
            }
        }
    }

    /// The brackets that snap onto the dragon.
    fn draw_lock(&self, c: &mut Canvas, t: f32) {
        if t < 0.8 {
            return;
        }
        let flicker = t < 0.96 && ((t - 0.8) / 0.04) as i32 % 2 == 1;
        let alpha = if flicker { 0.3 } else { 1. };
        let landed = ease(t, 0.8, 0.2);
        let breathe = 1. + 0.018 * (PI * t).sin();
        let size = (1.65 - 0.65 * landed) * breathe;
        let place = Transform::from_translate(CX, CY)
            .pre_concat(Transform::from_rotate(45. * (1. - landed)))
            .pre_scale(size, size);
        const HALF: f32 = 265.;
        const ARM: f32 = 62.;
        for (sx, sy) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)] {
            let points = [
                (sx * HALF, sy * (HALF - ARM)),
                (sx * HALF, sy * HALF),
                (sx * (HALF - ARM), sy * HALF),
            ];
            if let Some(path) = polyline(&points, false) {
                c.glow(&path, 4.5, 0xc4f4fb, alpha, place);
            }
        }
        let blink = t < 1.32 && (t < 1. || ((t - 1.) / 0.08) as i32 % 2 == 1);
        if !blink {
            let label = self.wide.text("TARGET LOCKED", 15.);
            c.text(&label, CX - label.width / 2., CY + 314., CYAN, 0.8);
        }
    }

    fn draw_title(&self, c: &mut Canvas, t: f32) {
        c.over(&self.panel, ease(t, 0.8, 0.35));
        let shown = ease(t, 1.05, 0.4);
        if shown <= 0. {
            return;
        }
        let slide = 90. * (1. - shown);
        let name = &self.name;
        c.text(name, 976. + slide, 532., WHITE, shown);
        // A light runs over the name once a loop.
        let sweep = (t - 2.9).rem_euclid(LOOP) / 0.9;
        if t > 2.9 && sweep < 1. {
            let x = 976. + sweep * name.width;
            if let Some(path) = &name.path {
                let mut light = paint(CYAN, 0.);
                let at = |x: f32| Point::from_xy(x - 976., 0.);
                if let Some(shader) = LinearGradient::new(
                    at(x - 70.),
                    at(x + 70.),
                    vec![
                        GradientStop::new(0., color(CYAN, 0.)),
                        GradientStop::new(0.5, color(0x35c9ee, 0.95)),
                        GradientStop::new(1., color(CYAN, 0.)),
                    ],
                    SpreadMode::Pad,
                    Transform::identity(),
                ) {
                    light.shader = shader;
                    let place = c.scale.pre_translate(976., 532.);
                    c.pixels
                        .fill_path(path, &light, FillRule::Winding, place, None);
                }
            }
        }
        let shown = ease(t, 1.15, 0.4);
        let under = self.title.text("DEVELOPMENT", 62.);
        c.text(&under, 976. + 140. * (1. - shown), 598., 0x8fdcee, shown);
    }

    /// The corners' small print: the status, the boot log, ONLINE, and the line running along the bottom.
    fn draw_status(&self, c: &mut Canvas, t: f32) {
        let shown = ease(t, 1.2, 0.4);
        for (i, (name, value)) in [
            ("SYS.STATUS", "ONLINE"),
            ("LINK", "SECURE // 0x4F4A"),
            ("BUILD", concat!("CDS-", env!("CARGO_PKG_VERSION"))),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 120. + i as f32 * 22.;
            c.text(&self.mono.text(name, 16.), 100., y, CYAN, 0.8 * shown);
            c.text(&self.mono.text(value, 16.), 205., y, CYAN, 0.8 * shown);
        }
        for (i, (line, start)) in BOOT.into_iter().enumerate() {
            let typed = ((t - start) * 55.).max(0.) as usize;
            // The lines are plain ASCII, so a letter is a byte.
            let text = self.mono.text(&line[..typed.min(line.len())], 16.);
            let last = i == BOOT.len() - 1;
            let (rgb, alpha) = if last { (WHITE, 1.) } else { (CYAN, 0.7) };
            c.text(&text, 100., 905. + i as f32 * 22., rgb, alpha);
        }
        if t > 2. && (t * 2.) as i32 % 2 == 0 {
            c.text(&self.mono.text("> _", 16.), 100., 1015., CYAN, 0.8);
        }
        let shown = ease(t, 1., 0.2);
        let online = self.wide.text("ONLINE", 15.);
        c.text(&online, 1770. - online.width, 82., CYAN, 0.8 * shown);
        let lit = if (t * 2.) as i32 % 2 == 0 { 1. } else { 0.25 };
        c.dot(1792., 77., 5., WHITE, lit * shown);

        let gone = t.rem_euclid(LOOP) / LOOP * self.ticker_step;
        c.pixels.draw_pixmap(
            -(gone.round() as i32),
            (1050. * c.scale.sy) as i32,
            self.ticker.as_ref(),
            &PixmapPaint {
                opacity: ease(t, 0.6, 0.4),
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
    }

    fn draw_diagnostics(&self, c: &mut Canvas, t: f32) {
        const X: f32 = 1180.;
        const Y: f32 = 118.;
        let shown = ease(t, 1.6, 0.3);
        if shown <= 0. {
            return;
        }
        let title = self.wide.text("SYSTEM DIAGNOSTICS", 15.);
        c.text(&title, X, Y, WHITE, 0.9 * shown);
        c.rect(X, Y + 13., 370. * shown, 2.5, LINE, 0.9);
        c.rect(X + 330., Y + 11.5, 40., 5., CYAN, shown);
        // Ten new rows of numbers a second, the same ones each loop.
        let tick = (t.rem_euclid(LOOP) * 10.) as u32;
        for row in 0..6 {
            let [a, b, c1, d] = noise(tick * 31 + row * 977).to_be_bytes();
            let [e, f, ..] = noise(tick * 31 + row * 977 + 500).to_be_bytes();
            let text = format!("0x{a:02X} {b:02X} {c1:02X} {d:02X} {e:02X} {f:02X}");
            let shown = ease(t, 1.75 + row as f32 * 0.05, 0.15);
            let y = Y + 45. + row as f32 * 20.;
            c.text(&self.mono.text(&text, 15.), X, y, DIM, 0.75 * shown);
        }
        for (i, name) in ["CPU", "MEM", "NET", "GPU", "PWR"].into_iter().enumerate() {
            let n = i as f32;
            let y = Y + 45. + n * 24.;
            let shown = ease(t, 1.9 + n * 0.06, 0.5);
            c.text(&self.mono.text(name, 15.), X + 206., y, CYAN, 0.85 * shown);
            if let Some(track) = polyline(
                &[
                    (X + 250., y - 9.),
                    (X + 370., y - 9.),
                    (X + 370., y - 1.),
                    (X + 250., y - 1.),
                ],
                true,
            ) {
                c.line(&track, 1.3, LINE, 0.7 * shown);
            }
            // Whole waves in a loop, so it goes round without a jump.
            let wave = |times: usize, phase: f32| (TAU * times as f32 * t / LOOP + phase).sin();
            let level = 0.55 + 0.28 * wave(1 + i % 3, n * 1.3) + 0.12 * wave(2 + (i * 2) % 5, 0.);
            c.rect(X + 251., y - 8., 118. * level * shown, 6., CYAN, 0.95);
        }
    }

    fn draw_traces(&self, c: &mut Canvas, t: f32) {
        for (points, start) in TRACES {
            let drawn = ease(t, start, 0.5);
            if drawn <= 0. {
                continue;
            }
            if let Some(path) = part(points, 0., drawn) {
                c.glow(&path, 2.2, LINE, 0.8, Transform::identity());
            }
            if t > start + 0.5 {
                let at = (t - start - 0.5).rem_euclid(1.5) / 1.5;
                if let Some(pulse) = part(points, at, at + 0.12) {
                    c.glow(&pulse, 3.4, WHITE, 1., Transform::identity());
                }
            }
            if let Some((x, y)) = points.last() {
                c.dot(*x, *y, 5., WHITE, drawn);
            }
        }
    }

    fn draw_loading(&self, c: &mut Canvas, t: f32) {
        const LEFT: f32 = 1000.;
        const RIGHT: f32 = 1700.;
        const Y: f32 = 735.;
        if t < 1.6 {
            return;
        }
        let done = t >= 2.7;
        let blink = done && t < 3.02 && ((t - 2.7) / 0.08) as i32 % 2 == 1;
        if !blink {
            let label = if done {
                "ACCESS GRANTED"
            } else {
                "INITIALIZING"
            };
            c.text(&self.wide.text(label, 15.), LEFT, Y - 13., CYAN, 0.8);
        }
        let loaded = ((t - 1.6) / 1.1).clamp(0., 1.);
        let percent = self.mono.text(&format!("{:03.0}%", loaded * 100.), 16.);
        c.text(&percent, RIGHT - percent.width, Y - 13., WHITE, 1.);
        if let Some(track) = polyline(
            &[
                (LEFT, Y - 5.),
                (RIGHT, Y - 5.),
                (RIGHT, Y + 5.),
                (LEFT, Y + 5.),
            ],
            true,
        ) {
            c.line(&track, 1.6, LINE, 0.8);
        }
        let width = (RIGHT - LEFT - 4.) * (1. - (1. - loaded).powi(2));
        c.rect(LEFT, Y - 11., width, 22., 0x4fdce8, 0.12);
        c.rect(LEFT + 2., Y - 3., width, 6., 0x72e1e6, 1.);
        let shine = (t - 2.7).rem_euclid(3.);
        if done && shine < 1. {
            let x = LEFT + 2. + shine * (width - 60.);
            c.rect(x, Y - 3., 60., 6., WHITE, 0.9);
        }
    }

    fn draw_spectrum(&self, c: &mut Canvas, t: f32) {
        let shown = ease(t, 2., 0.3);
        if shown <= 0. {
            return;
        }
        let label = self.wide.text("AUDIO // SPECTRUM", 14.);
        c.text(&label, 1150., 905., CYAN, 0.65 * shown);
        for i in 0..22_usize {
            let phase = (i as f32 * 2.399) % TAU;
            let wave = |times: usize, phase: f32| (TAU * times as f32 * t / LOOP + phase).sin();
            let a = wave(1 + (i * 7) % 6, phase).abs();
            let b = 0.5 + 0.5 * wave(3 + (i * 5) % 7, phase * 2.);
            let h = (4. + 54. * a * (0.45 + 0.55 * b)) * shown + 2.;
            let x = 1146. + i as f32 * 12.5;
            let rgb = if i % 5 == 0 { WHITE } else { 0x72e1e6 };
            c.rect(x - 2.5, 990. - h - 2.5, 13., h + 5., rgb, 0.13);
            c.rect(x, 990. - h, 8., h, rgb, 0.95);
        }
        for (i, line) in ["LAT 37.7749  LON -122.4194", "SIGNAL ||||||||||  100%"]
            .into_iter()
            .enumerate()
        {
            let y = 961. + i as f32 * 22.;
            c.text(&self.mono.text(line, 16.), 1434., y, CYAN, 0.85 * shown);
        }
    }
}

/// Bits of the picture jump sideways for a moment: as the dragon and the title land, and once a loop.
fn glitch(pixels: &mut [u8], (width, height): (u32, u32), t: f32) {
    const BURSTS: [(f32, f32); 5] = [
        (0.04, 0.14),
        (0.88, 0.95),
        (1.13, 1.22),
        (2.66, 2.72),
        (4.4, 4.5),
    ];
    let within = |t: f32| BURSTS.iter().any(|&(from, to)| t >= from && t < to);
    let on = if t < LOOP {
        within(t)
    } else {
        (4.4..4.5).contains(&t.rem_euclid(LOOP))
    };
    if !on {
        return;
    }
    let row = width as usize * 4;
    let frame = (t * 20.) as u32;
    for band in 0..7 {
        let seed = noise(frame * 131 + band);
        let top = seed % height;
        let tall = height / 60 + noise(seed) % (height / 14).max(1);
        let shift = (noise(seed + 1) % (width / 12).max(1)) as usize * 4;
        for y in top..(top + tall).min(height) {
            let line = &mut pixels[y as usize * row..][..row];
            if seed & 1 == 0 {
                line.copy_within(..row - shift, shift);
            } else {
                line.copy_within(shift.., 0);
            }
        }
    }
}

/// The grid and the frame.
fn draw_back(size: (u32, u32)) -> Option<Pixmap> {
    let mut c = Canvas::new(size)?;
    c.pixels.fill(color(0x050a11, 1.));
    for i in 0..64 {
        let main = i % 5 == 2;
        let alpha = if main { 0.3 } else { 0.09 };
        c.rect(i as f32 * 30., 0., 1.6, SHEET.1, 0x2a6a88, alpha);
        if i < 36 {
            let main = i % 5 == 3;
            let alpha = if main { 0.3 } else { 0.09 };
            c.rect(0., i as f32 * 30., SHEET.0, 1.6, 0x2a6a88, alpha);
        }
    }
    // The cross through the radar, and the frame.
    c.rect(960., 42., 1.8, 996., LINE, 0.5);
    c.rect(130., 41., 1660., 1.8, LINE, 0.6);
    c.rect(130., 1037., 1660., 1.8, LINE, 0.6);
    for (x, y, sx, sy) in [
        (42., 42., 1., 1.),
        (1878., 42., -1., 1.),
        (42., 1038., 1., -1.),
        (1878., 1038., -1., -1.),
    ] {
        let corner = polyline(&[(x + 78. * sx, y), (x, y), (x, y + 78. * sy)], false)?;
        c.line(&corner, 5., 0x55cde4, 0.95);
    }
    for (y, tip) in [(52., 70.), (1028., 1010.)] {
        let mark = polyline(&[(947., y), (973., y), (960., tip)], true)?;
        c.fill(&mark, WHITE, 1., Transform::identity());
    }
    // Faint dark lines across it, as on an old screen.
    for y in (0..size.1).step_by(3) {
        let line = Rect::from_xywh(0., y as f32, size.0 as f32, 1.)?;
        c.pixels
            .fill_rect(line, &paint(0, 0.2), Transform::identity(), None);
    }
    Some(c.pixels)
}

/// The title's panel.
fn draw_panel(size: (u32, u32)) -> Option<Layer> {
    let mut c = Canvas::new(size)?;
    let outline = polyline(
        &[
            (953., 421.),
            (1769., 421.),
            (1769., 638.),
            (1747., 659.),
            (931., 659.),
            (931., 443.),
        ],
        true,
    )?;
    c.fill(&outline, 0x0a1a27, 0.96, Transform::identity());
    c.line(&outline, 2.2, LINE, 0.95);
    c.rect(970., 410., 150., 3.5, LINE, 0.9);
    c.rect(1130., 410., 24., 3.5, LINE, 0.9);
    c.rect(1580., 666., 150., 3.5, LINE, 0.9);
    for i in 0..8 {
        let x = 1632. + i as f32 * 13.;
        let hatch = polyline(
            &[(x, 646.), (x + 13., 626.), (x + 20., 626.), (x + 7., 646.)],
            true,
        )?;
        c.fill(&hatch, 0x55cde4, 1., Transform::identity());
    }
    Layer::cut(&c, 925., 405., 1775., 675.)
}

/// The dragon and its glow at this size, on nothing.
fn emblem(size: (u32, u32)) -> Option<Layer> {
    /// Its height on the sheet.
    const TALL: f32 = 474.;
    let mask = image::load_from_memory(EMBLEM).ok()?.to_luma8();
    let tint = |mask: &image::GrayImage, rgb: u32| {
        let color = color(rgb, 1.).to_color_u8();
        let data = mask
            .pixels()
            .flat_map(|p| {
                let a = u16::from(p.0[0]);
                let part = |c: u8| (u16::from(c) * a / 255) as u8;
                let made = PremultipliedColorU8::from_rgba(
                    part(color.red()),
                    part(color.green()),
                    part(color.blue()),
                    a as u8,
                );
                made.map_or([0; 4], |c| [c.red(), c.green(), c.blue(), c.alpha()])
            })
            .collect();
        Pixmap::from_vec(data, IntSize::from_wh(mask.width(), mask.height())?)
    };
    let mut c = Canvas::new(size)?;
    let base = c.scale;
    let mut put = |picture: &Pixmap, tall: f32, alpha: f32| {
        let scale = tall / picture.height() as f32;
        let place = base
            .pre_translate(
                CX + 1. - picture.width() as f32 * scale / 2.,
                CY - tall / 2.,
            )
            .pre_scale(scale, scale);
        let paint = PixmapPaint {
            opacity: alpha,
            quality: FilterQuality::Bilinear,
            ..Default::default()
        };
        c.pixels
            .draw_pixmap(0, 0, picture.as_ref(), &paint, place, None);
    };
    // The glow, from a small copy with room round it: a blur has no detail to lose.
    const SMALL: u32 = 120;
    const ROOM: u32 = 20;
    let wide = mask.width() * SMALL / mask.height();
    let small = image::imageops::thumbnail(&mask, wide, SMALL);
    let mut roomy = image::GrayImage::new(wide + ROOM * 2, SMALL + ROOM * 2);
    image::imageops::overlay(&mut roomy, &small, i64::from(ROOM), i64::from(ROOM));
    let tall = TALL * (SMALL + ROOM * 2) as f32 / SMALL as f32;
    for (blur, alpha) in [(7., 0.75), (2.6, 0.9)] {
        let glow = tint(&image::imageops::blur(&roomy, blur), 0x2ba5e0)?;
        put(&glow, tall, alpha);
    }
    // Made at the size it is drawn first: drawn smaller in one step, its edges would be rough.
    let height = ((TALL * base.sy).round() as u32).max(1);
    let width = (mask.width() * height / mask.height()).max(1);
    let sharp =
        image::imageops::resize(&mask, width, height, image::imageops::FilterType::Triangle);
    put(&tint(&sharp, 0xe6f8ff)?, TALL, 1.);
    Layer::cut(&c, CX - 310., CY - 317., CX + 310., CY + 317.)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (480, 270);

    #[test]
    fn every_moment_is_a_whole_opaque_picture() {
        let scene = Scene::new(SIZE).unwrap();
        for i in 0..60 {
            let picture = scene.draw(i as f32 * 0.2).unwrap();
            assert_eq!(picture.len(), (SIZE.0 * SIZE.1 * 4) as usize);
            assert!(picture.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        }
    }

    #[test]
    fn the_loop_ends_where_it_starts() {
        let scene = Scene::new(SIZE).unwrap();
        let (a, b) = (scene.draw(LOOP).unwrap(), scene.draw(LOOP * 2.).unwrap());
        let far = a.iter().zip(&b).filter(|(a, b)| a.abs_diff(**b) > 24);
        // Rounding moves an edge a little; nothing jumps.
        assert!(far.count() < a.len() / 500);
    }

    /// Pictures to look at: `HUD_PICTURES=<folder> cargo test hud -- --ignored --nocapture`.
    #[test]
    #[ignore = "writes pictures to look at"]
    fn write_pictures() {
        let folder = std::env::var("HUD_PICTURES").unwrap();
        let size = (1080, 608);
        let started = std::time::Instant::now();
        let scene = Scene::new(size).unwrap();
        println!("made in {:?}", started.elapsed());
        for t in [0.3, 0.9, 1.18, 1.6, 2.4, 3.3, 4.45, 8., 9.] {
            let started = std::time::Instant::now();
            let mut picture = scene.draw(t).unwrap();
            println!("{t}: {:?}", started.elapsed());
            for px in picture.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            let picture = image::RgbaImage::from_raw(size.0, size.1, picture).unwrap();
            picture.save(format!("{folder}/hud-{t}.png")).unwrap();
        }
    }
}
