//! A PS2 save's icon, as the console's browser shows it: its icon.sys (the title, the colours behind the icon, the
//! lights, and which model files to show), the 3D models it names (.ico), and a small renderer that draws one into a
//! picture. The PS2 pack's `icon.ts` and `iconRenderer.ts`; an installed game's text icon.sys is `hdd.ts`'s.
//!
//! A model is a header (magic 0x00010000, shape count, texture type, a float, vertex count), then per vertex a place
//! for each animation shape and a normal (four 4.12 words each), a texture coordinate (two 4.12 words) and a colour
//! (0x80 is full). Then the animation: a header (magic 1, frame length, speed, play offset, frame count) and its
//! frames (16 bytes, and 8 for each key past the first). A texture follows when bit 2 of the type is set: 128x128
//! pixels of 16-bit ABGR1555, run-length compressed when bit 3 is set too.

use super::memory_card::icon_title;

type Vec3 = [f32; 3];

#[derive(Clone, Debug, PartialEq)]
pub struct IconSys {
    pub title: Option<String>,
    /// How opaque the background is: 0 (clear) to 1.
    background_alpha: f32,
    /// The background's corners: top left, top right, bottom left, bottom right; 0 to 1.
    background: [Vec3; 4],
    light_directions: [Vec3; 3],
    light_colors: [Vec3; 3],
    ambient: Vec3,
    /// The model files shown in the list, while copying and while deleting.
    pub models: [String; 3],
}

#[derive(Debug)]
pub struct Model {
    /// Per shape, every vertex.
    shapes: Vec<Vec<Vec3>>,
    normals: Vec<Vec3>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<Vec3>,
    /// Frames one loop of the animation takes.
    frame_length: f32,
    speed: f32,
    /// 128x128 RGB, 0 to 1.
    texture: Option<Vec<Vec3>>,
    /// What puts every shape into a ball of radius 1.
    center: Vec3,
    scale: f32,
}

const TEXTURE: usize = 128;
const TEXTURE_BYTES: usize = TEXTURE * TEXTURE * 2;

fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

fn f32_at(b: &[u8], o: usize) -> f32 {
    f32::from_bits(u32_at(b, o))
}

/// A 4.12 fixed-point word.
fn fixed(b: &[u8], o: usize) -> f32 {
    f32::from(i16::from_le_bytes([b[o], b[o + 1]])) / 4096.
}

fn name(b: &[u8]) -> String {
    b.iter()
        .take_while(|c| **c != 0)
        .filter(|c| (0x20..0x7f).contains(*c))
        .map(|c| char::from(*c))
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Reads a save's icon.sys.
pub fn parse_icon_sys(b: &[u8]) -> Result<IconSys, String> {
    if b.len() < 964 {
        return Err(format!("Its icon.sys is too short ({} bytes).", b.len()));
    }
    if !b.starts_with(b"PS2D") {
        return Err("Its icon.sys is not one (it does not start with PS2D).".into());
    }
    let color = |o: usize| [0, 4, 8].map(|i| (u32_at(b, o + i) & 0xff) as f32 / 255.);
    let floats = |o: usize| [0, 4, 8].map(|i| f32_at(b, o + i));
    Ok(IconSys {
        title: icon_title(b),
        background_alpha: (u32_at(b, 12) as f32 / 128.).min(1.),
        background: [16, 32, 48, 64].map(color),
        light_directions: [80, 96, 112].map(floats),
        light_colors: [128, 144, 160].map(floats),
        ambient: floats(176),
        models: [260, 324, 388].map(|o| name(&b[o..o + 64])),
    })
}

/// Reads an installed game's icon.sys: "PS2X", then `key = value` lines.
pub fn parse_install_sys(b: &[u8]) -> Option<IconSys> {
    if !b.starts_with(b"PS2X") {
        return None;
    }
    let text: String = b.iter().map(|c| char::from(*c)).collect();
    let line = |key: &str| {
        text.lines()
            .filter_map(|l| l.split_once('='))
            .filter(|(k, _)| k.trim().eq_ignore_ascii_case(key))
            .map(|(_, v)| v.trim_matches(|c: char| c.is_whitespace() || c == '\0'))
            .next_back()
    };
    let numbers = |key: &str, over: f32| {
        let mut parts = line(key).unwrap_or_default().split(',');
        [(); 3].map(|()| {
            parts
                .next()
                .and_then(|p| p.trim().parse::<f32>().ok())
                .unwrap_or_default()
                / over
        })
    };
    let title: Vec<&str> = [line("title0"), line("title1")]
        .into_iter()
        .flatten()
        .filter(|t| !t.is_empty())
        .collect();
    Some(IconSys {
        title: (!title.is_empty()).then(|| title.join(" ")),
        background_alpha: line("bgcola")
            .and_then(|a| a.parse::<f32>().ok())
            .map_or(1., |a| (a / 128.).clamp(0., 1.)),
        background: ["bgcol0", "bgcol1", "bgcol2", "bgcol3"].map(|k| numbers(k, 255.)),
        light_directions: ["lightdir0", "lightdir1", "lightdir2"].map(|k| numbers(k, 1.)),
        light_colors: ["lightcol0", "lightcol1", "lightcol2"].map(|k| numbers(k, 128.)),
        ambient: numbers("lightcolamb", 128.),
        models: ["list.ico", "list.ico", "del.ico"].map(str::to_owned),
    })
}

/// Reads a .ico model.
pub fn parse_model(b: &[u8]) -> Result<Model, String> {
    let need = |end: usize, what: &str| {
        if end > b.len() {
            Err(format!("The icon ends in its {what}."))
        } else {
            Ok(())
        }
    };
    need(20, "header")?;
    if u32_at(b, 0) != 0x0001_0000 {
        return Err("This is not a PS2 icon.".into());
    }
    let (shapes, kind, count) = (u32_at(b, 4) as usize, u32_at(b, 8), u32_at(b, 16) as usize);
    if !(1..=64).contains(&shapes) {
        return Err(format!("The icon has {shapes} animation shapes."));
    }
    if !(1..=65535).contains(&count) || !count.is_multiple_of(3) {
        return Err(format!("The icon has {count} vertices."));
    }
    let size = shapes * 8 + 16;
    let mut at = 20 + count * size;
    need(at, "vertices")?;
    let place = |o: usize| [0, 2, 4].map(|i| fixed(b, o + i));
    let vertex = |i: usize| 20 + i * size;
    let all: Vec<Vec<Vec3>> = (0..shapes)
        .map(|s| (0..count).map(|i| place(vertex(i) + s * 8)).collect())
        .collect();
    let rest = |i: usize| vertex(i) + shapes * 8;

    need(at + 20, "animation")?;
    if u32_at(b, at) != 1 {
        return Err("The icon's animation is missing.".into());
    }
    let (frame_length, speed, frames) = (u32_at(b, at + 4), f32_at(b, at + 8), u32_at(b, at + 16));
    at += 20;
    for _ in 0..frames {
        need(at + 16, "animation")?;
        at += 16 + 8 * (u32_at(b, at + 4) as usize).saturating_sub(1);
    }
    need(at, "animation")?;
    let texture = (kind & 4 != 0)
        .then(|| {
            if kind & 8 != 0 {
                unpack(&b[at..])
            } else {
                b[at..].iter().copied().take(TEXTURE_BYTES).collect()
            }
        })
        .filter(|raw| raw.len() == TEXTURE_BYTES)
        .map(|raw| {
            raw.as_chunks::<2>()
                .0
                .iter()
                .map(|p| color_of(u16::from_le_bytes(*p)))
                .collect()
        });

    // A ball around every shape, so that the icon keeps its size while it moves.
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in all.iter().flatten() {
        for k in 0..3 {
            low[k] = low[k].min(p[k]);
            high[k] = high[k].max(p[k]);
        }
    }
    let center = [0, 1, 2].map(|k| (low[k] + high[k]) / 2.);
    let radius = all
        .iter()
        .flatten()
        .map(|p| length([0, 1, 2].map(|k| p[k] - center[k])))
        .fold(0., f32::max);
    Ok(Model {
        shapes: all,
        normals: (0..count).map(|i| place(rest(i))).collect(),
        uvs: (0..count)
            .map(|i| [fixed(b, rest(i) + 8), fixed(b, rest(i) + 10)])
            .collect(),
        colors: (0..count)
            .map(|i| [12, 13, 14].map(|o| (f32::from(b[rest(i) + o]) / 128.).min(1.)))
            .collect(),
        frame_length: frame_length.max(1) as f32,
        speed: if speed.is_finite() && speed > 0. {
            speed
        } else {
            1.
        },
        texture,
        center,
        scale: if radius > 0. { 1. / radius } else { 1. },
    })
}

/// A texture's run-length coding: its size, then 16-bit codes. Below 0x8000 the next pixel comes that many times;
/// from there on, 0x10000 less the code pixels follow as they are.
fn unpack(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let Some(size) = b.get(..4).map(|b| u32_at(b, 0) as usize) else {
        return out;
    };
    let b = &b[4..b.len().min(size.saturating_add(4))];
    let mut at = 0;
    while at + 2 <= b.len() && out.len() < TEXTURE_BYTES {
        let code = usize::from(u16::from_le_bytes([b[at], b[at + 1]]));
        at += 2;
        if code >= 0x8000 {
            let end = at + (0x10000 - code) * 2;
            out.extend(&b[at..end.min(b.len())]);
            at = end;
        } else {
            let Some(pixel) = b.get(at..at + 2) else {
                break;
            };
            for _ in 0..code.min(TEXTURE_BYTES / 2) {
                out.extend(pixel);
            }
            at += 2;
        }
    }
    out.truncate(TEXTURE_BYTES);
    out
}

/// A 16-bit pixel, red in the low bits.
fn color_of(c: u16) -> Vec3 {
    [0, 5, 10].map(|shift| {
        let five = c >> shift & 31;
        f32::from(five << 3 | five >> 2) / 255.
    })
}

fn length(v: Vec3) -> f32 {
    dot(v, v).sqrt()
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn normal(v: Vec3) -> Vec3 {
    let l = length(v);
    if l > 0. { v.map(|x| x / l) } else { v }
}

impl Model {
    /// The shape at `seconds`, the next one, and how far it is towards that (0 to 1).
    fn shape_at(&self, seconds: f32) -> (usize, usize, f32) {
        let n = self.shapes.len();
        if n < 2 {
            return (0, 0, 0.);
        }
        let frame = (seconds * 60. * self.speed) % self.frame_length;
        let per = self.frame_length / n as f32;
        let shape = ((frame / per) as usize).min(n - 1);
        (shape, (shape + 1) % n, (frame - shape as f32 * per) / per)
    }

    fn texel(&self, uv: [f32; 2]) -> Vec3 {
        let Some(t) = &self.texture else {
            return [1.; 3];
        };
        let last = TEXTURE as f32 - 1.;
        let [x, y] = uv.map(|v| (v * TEXTURE as f32 - 0.5).clamp(0., last));
        let (x0, y0) = (x as usize, y as usize);
        let (x1, y1) = ((x0 + 1).min(TEXTURE - 1), (y0 + 1).min(TEXTURE - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        [0, 1, 2].map(|k| {
            let row = |y: usize| t[y * TEXTURE + x0][k] * (1. - fx) + t[y * TEXTURE + x1][k] * fx;
            row(y0) * (1. - fy) + row(y1) * fy
        })
    }
}

/// A picture of `size` by `size` pixels in BGRA (as GPUI takes it, not multiplied by its alpha), `seconds` into the
/// icon's turn and animation; `background` puts the save's colours behind it.
pub fn render(
    model: Option<&Model>,
    sys: Option<&IconSys>,
    background: bool,
    size: usize,
    seconds: f32,
) -> Vec<u8> {
    let mut colors = vec![[0f32; 4]; size * size];
    if let Some(sys) = sys.filter(|_| background) {
        let [tl, tr, bl, br] = sys.background;
        for (i, c) in colors.iter_mut().enumerate() {
            let [x, y] = [i % size, i / size].map(|v| (v as f32 + 0.5) / size as f32);
            let [r, g, b] = [0, 1, 2].map(|k| {
                (tl[k] * (1. - x) + tr[k] * x) * (1. - y) + (bl[k] * (1. - x) + br[k] * x) * y
            });
            *c = [r, g, b, sys.background_alpha];
        }
    }
    if let Some(model) = model {
        draw(model, sys, size, seconds, &mut colors);
    }
    colors
        .iter()
        .flat_map(|[r, g, b, a]| [b, g, r, a].map(|v| (v * 255. + 0.5) as u8))
        .collect()
}

/// The same at half the size, each pixel out of four: smooth edges for a small picture.
pub fn render_smooth(model: &Model, sys: Option<&IconSys>, size: usize, seconds: f32) -> Vec<u8> {
    let large = render(Some(model), sys, false, size * 2, seconds);
    let mut out = Vec::with_capacity(size * size * 4);
    for i in 0..size * size {
        let (x, y) = (i % size * 2, i / size * 2);
        let four = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)]
            .map(|(x, y)| &large[(y * size * 2 + x) * 4..][..4]);
        let alpha: u32 = four.iter().map(|p| u32::from(p[3])).sum();
        for k in 0..3 {
            let sum: u32 = four.iter().map(|p| u32::from(p[k]) * u32::from(p[3])).sum();
            out.push((sum / alpha.max(1)) as u8);
        }
        out.push((alpha / 4) as u8);
    }
    out
}

fn draw(model: &Model, sys: Option<&IconSys>, size: usize, seconds: f32, colors: &mut [[f32; 4]]) {
    /// A corner on its way to the screen.
    #[derive(Clone, Copy)]
    struct Corner {
        x: f32,
        y: f32,
        /// One over its distance: what is divided by it runs evenly across the picture.
        near: f32,
        normal: Vec3,
    }
    // As far away as the console's browser has it: 30 degrees from top to bottom.
    const DISTANCE: f32 = 4.2;
    let focal = 1. / (std::f32::consts::PI / 12.).tan();
    // It turns about its height, tipped a little towards the viewer. The console's y points down.
    let ((sy, cy), (sp, cp)) = ((0.4 + seconds * 0.6).sin_cos(), 0.12f32.sin_cos());
    let turn = |v: Vec3| {
        [
            cy * v[0] + sy * v[2],
            sp * sy * v[0] - cp * v[1] - sp * cy * v[2],
            -cp * sy * v[0] - sp * v[1] + cp * cy * v[2],
        ]
    };
    let lit = sys.filter(|s| {
        s.ambient.iter().any(|v| *v > 0.) || s.light_colors.iter().flatten().any(|v| *v > 0.)
    });
    let lights = lit.map(|s| {
        let away = s.light_directions.map(|d| normal(d.map(|v| -(v + 1e-6))));
        (s.ambient, away, s.light_colors)
    });
    let (shape, next, part) = model.shape_at(seconds);
    let half = size as f32 / 2.;
    let corners: Vec<Corner> = (0..model.normals.len())
        .map(|i| {
            let (a, b) = (model.shapes[shape][i], model.shapes[next][i]);
            let p = turn(
                [0, 1, 2].map(|k| (a[k] + (b[k] - a[k]) * part - model.center[k]) * model.scale),
            );
            let near = 1. / (DISTANCE - p[2]);
            Corner {
                x: half + focal * p[0] * near * half,
                y: half - focal * p[1] * near * half,
                near,
                normal: turn(model.normals[i]),
            }
        })
        .collect();
    let mut depth = vec![0f32; size * size];
    for (t, c) in corners.as_chunks::<3>().0.iter().enumerate() {
        let area = (c[1].x - c[0].x) * (c[2].y - c[0].y) - (c[2].x - c[0].x) * (c[1].y - c[0].y);
        if !area.is_finite() || area == 0. {
            continue;
        }
        // Counter-clockwise is the front, which on a screen whose y points down is a negative area.
        let side = if area < 0. { 1. } else { -1. };
        let range = |values: [f32; 3]| {
            let low = values.into_iter().fold(f32::MAX, f32::min).max(0.) as usize;
            let high = values.into_iter().fold(f32::MIN, f32::max).max(0.) as usize;
            low..(high + 1).min(size)
        };
        for y in range([c[0].y, c[1].y, c[2].y]) {
            for x in range([c[0].x, c[1].x, c[2].x]) {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let edge = |a: Corner, b: Corner| {
                    ((b.x - a.x) * (py - a.y) - (px - a.x) * (b.y - a.y)) / area
                };
                let w = [edge(c[1], c[2]), edge(c[2], c[0]), edge(c[0], c[1])];
                if w.iter().any(|w| *w < 0.) {
                    continue;
                }
                let near = w[0] * c[0].near + w[1] * c[1].near + w[2] * c[2].near;
                let at = y * size + x;
                if near < depth[at] {
                    continue;
                }
                depth[at] = near;
                let w = [0, 1, 2].map(|i| w[i] * c[i].near / near);
                let mix = |v: [f32; 3]| w[0] * v[0] + w[1] * v[1] + w[2] * v[2];
                let own = |i: usize| t * 3 + i;
                let light = match &lights {
                    None => [1.; 3],
                    Some((ambient, away, light)) => {
                        let n = normal(
                            [0, 1, 2].map(|k| side * mix([0, 1, 2].map(|i| c[i].normal[k]))),
                        );
                        let falls = away.map(|d| dot(n, d).max(0.));
                        [0, 1, 2].map(|k| {
                            let sum: f32 = (0..3).map(|l| light[l][k] * falls[l]).sum();
                            (ambient[k] + sum).clamp(0., 1.)
                        })
                    }
                };
                let uv = [0, 1].map(|k| mix([0, 1, 2].map(|i| model.uvs[own(i)][k])));
                let texel = model.texel(uv);
                let rgb = [0, 1, 2].map(|k| {
                    let color = mix([0, 1, 2].map(|i| model.colors[own(i)][k]));
                    (texel[k] * color * light[k]).clamp(0., 1.)
                });
                colors[at] = [rgb[0], rgb[1], rgb[2], 1.];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(out: &mut Vec<u8>, words: &[u32]) {
        words.iter().for_each(|w| out.extend(w.to_le_bytes()));
    }

    fn halves(out: &mut Vec<u8>, halves: &[u16]) {
        halves.iter().for_each(|w| out.extend(w.to_le_bytes()));
    }

    /// One triangle with two shapes (the pack's test has the same), the texture after it.
    fn model(kind: u32, texture: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        words(&mut out, &[0x0001_0000, 2, kind, 1f32.to_bits(), 3]);
        for i in 0..3u16 {
            halves(&mut out, &[i * 4096, 0, 0, 0]);
            halves(&mut out, &[i * 4096, 4096, 0, 0]);
            halves(&mut out, &[0, 0, 4096, 0]);
            halves(&mut out, &[2048, 1024]);
            out.extend([0x80, 0x40, 0, 0x80]);
        }
        words(&mut out, &[1, 60, 2f32.to_bits(), 0, 2]);
        words(&mut out, &[0, 3, 0, 0, 0, 0, 0, 0]);
        words(&mut out, &[1, 1, 0, 0]);
        out.extend(texture);
        out
    }

    #[test]
    fn reads_a_model() {
        let m = parse_model(&model(0, &[])).unwrap();
        assert_eq!(m.shapes[0], [[0., 0., 0.], [1., 0., 0.], [2., 0., 0.]]);
        assert_eq!(m.shapes[1], [[0., 1., 0.], [1., 1., 0.], [2., 1., 0.]]);
        assert_eq!(m.normals[0], [0., 0., 1.]);
        assert_eq!(m.uvs[0], [0.5, 0.25]);
        assert_eq!(m.colors[0], [1., 0.5, 0.]);
        assert_eq!((m.frame_length, m.speed), (60., 2.));
        assert!(m.texture.is_none());
        assert_eq!(m.center, [1., 0.5, 0.]);
        assert!((m.scale - 1. / 1.25f32.sqrt()).abs() < 1e-6);
    }

    #[test]
    fn reads_textures_plain_and_packed() {
        let (red, green, blue) = ([1., 0., 0.], [0., 1., 0.], [0., 0., 1.]);
        let mut raw = vec![0; TEXTURE_BYTES];
        (raw[0], raw[3]) = (0x1f, 0x7c);
        let t = parse_model(&model(4, &raw)).unwrap().texture.unwrap();
        assert_eq!(t[..2], [red, blue]);
        // Two pixels as they are, then one for all the rest.
        let mut packed = Vec::new();
        words(&mut packed, &[10]);
        let rest = (TEXTURE * TEXTURE - 2) as u16;
        halves(&mut packed, &[0xfffe, 0x001f, 0x03e0, rest, 0x7c00]);
        let t = parse_model(&model(12, &packed)).unwrap().texture.unwrap();
        assert_eq!(t[..3], [red, green, blue]);
        assert_eq!(t[TEXTURE * TEXTURE - 1], blue);
        // It stops at its size.
        let mut short = Vec::new();
        words(&mut short, &[4]);
        halves(&mut short, &[5, 0x1234, 0x0909, 0x0909]);
        assert_eq!(unpack(&short).len(), 10);
        assert_eq!(color_of(0x7fff), [1.; 3]);
        assert_eq!(color_of(0x10)[0], 132. / 255.);
    }

    #[test]
    fn refuses_what_is_no_model() {
        assert!(parse_model(&[0; 40]).is_err());
        let whole = model(4, &[7; 100]);
        let e = parse_model(&whole[..60]).unwrap_err();
        assert!(e.contains("vertices"), "{e}");
        for n in 0..whole.len() {
            let _ = parse_model(&whole[..n]);
            let mut bad = whole.clone();
            bad[n] ^= 0xff;
            if let Ok(m) = parse_model(&bad) {
                render(Some(&m), None, false, 16, 0.3);
            }
        }
    }

    #[test]
    fn steps_through_the_shapes() {
        let m = parse_model(&model(0, &[])).unwrap();
        assert_eq!(m.shape_at(0.), (0, 1, 0.));
        assert_eq!(m.shape_at(0.125), (0, 1, 0.5));
        assert_eq!(m.shape_at(0.375), (1, 0, 0.5));
    }

    /// An icon.sys with white light from the viewer's side, over four colours.
    fn sys() -> Vec<u8> {
        let mut b = vec![0; 964];
        b[..4].copy_from_slice(b"PS2D");
        b[6] = 4;
        let mut at = |o: usize, v: u32| b[o..o + 4].copy_from_slice(&v.to_le_bytes());
        at(12, 0x60);
        [10, 20, 30]
            .iter()
            .enumerate()
            .for_each(|(i, v)| at(16 + i * 4, *v));
        at(80, 0.5f32.to_bits());
        at(176, 0.75f32.to_bits());
        b[192..198].copy_from_slice(&[0x82, 0x60, 0x82, 0x61, 0x82, 0x62]);
        for (o, name) in [(260, "list.ico"), (324, "copy.ico"), (388, "del.ico")] {
            b[o..o + name.len()].copy_from_slice(name.as_bytes());
        }
        b
    }

    #[test]
    fn reads_icon_sys() {
        let s = parse_icon_sys(&sys()).unwrap();
        assert_eq!(s.title.as_deref(), Some("AB C"));
        assert_eq!(s.background_alpha, 0.75);
        assert_eq!(s.background[0], [10., 20., 30.].map(|v: f32| v / 255.));
        assert_eq!(s.light_directions[0][0], 0.5);
        assert_eq!(s.ambient[0], 0.75);
        assert_eq!(s.models, ["list.ico", "copy.ico", "del.ico"]);
        assert!(parse_icon_sys(&[0; 964]).unwrap_err().contains("PS2D"));
        assert!(parse_icon_sys(b"PS2D").is_err());
    }

    #[test]
    fn reads_an_installed_games_icon_sys() {
        let s = parse_install_sys(
            b"PS2X\r\ntitle0 = SOCOM II\r\ntitle1 = U.S. NAVY SEALS\r\nbgcola = 64\r\nbgcol1 = 51, 51, 51\r\nlightdir1 =  0.0, -0.4, -1.5\r\nlightcolamb = 64, 64, 64\r\n",
        )
        .unwrap();
        assert_eq!(s.title.as_deref(), Some("SOCOM II U.S. NAVY SEALS"));
        assert_eq!(s.background_alpha, 0.5);
        assert_eq!(s.background[1], [0.2; 3]);
        assert_eq!(s.light_directions[1], [0., -0.4, -1.5]);
        assert_eq!(s.ambient, [0.5; 3]);
        assert_eq!(s.models, ["list.ico", "list.ico", "del.ico"]);
        assert!(parse_install_sys(&[1, 2, 3]).is_none());
    }

    #[test]
    fn draws_the_model_over_its_background() {
        // A square facing the viewer: two triangles, white.
        let mut b = Vec::new();
        words(&mut b, &[0x0001_0000, 1, 0, 0, 6]);
        let (one, less) = (4096u16, (-4096i16) as u16);
        for (x, y) in [
            (less, less),
            (one, less),
            (one, one),
            (less, less),
            (one, one),
            (less, one),
        ] {
            halves(&mut b, &[x, y, 0, 0, 0, 0, one, 0, 0, 0]);
            b.extend([0x80; 4]);
        }
        words(&mut b, &[1, 1, 1f32.to_bits(), 0, 0]);
        let m = parse_model(&b).unwrap();
        let picture = render(Some(&m), None, false, 64, 0.);
        let pixel = |p: &[u8], x: usize, y: usize| p[(y * 64 + x) * 4..][..4].to_vec();
        assert_eq!(pixel(&picture, 32, 32), [255; 4]);
        assert_eq!(pixel(&picture, 0, 0), [0; 4]);
        // Its save's colours fill the corners; the light there is ambient, red only.
        let s = parse_icon_sys(&sys()).unwrap();
        let picture = render(Some(&m), Some(&s), true, 64, 0.);
        assert_eq!(pixel(&picture, 0, 0), [30, 20, 10, 191]);
        assert_eq!(pixel(&picture, 32, 32), [0, 0, 191, 255]);
        // The small one is the same with soft edges.
        let small = render_smooth(&m, None, 32, 0.);
        assert_eq!(small[(16 * 32 + 16) * 4..][..4], [255; 4]);
        assert!(
            small
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| (1..255).contains(&p[3]))
        );
        assert!(render(None, None, true, 8, 0.).iter().all(|b| *b == 0));
    }
}
