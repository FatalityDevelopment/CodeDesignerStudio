//! The handles on what is selected: arrows to move it along an axis, a square to move it over the ground, a ring to
//! turn it, and a stick to scale it. They are lines in the world, always as large on the screen.

use crate::{
    matrix::{Matrix, Vec3, compose, multiply, position_of},
    render::{Camera, Line},
    scene::{dot, sub},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tool {
    Select,
    Move,
    Turn,
    Scale,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handle {
    /// Along X, Y or Z.
    Axis(usize),
    /// Over the ground, at the height it has.
    Ground,
    Turn,
    Scale,
}

/// In pixels.
const SIZE: f32 = 90.;
const REACH: f32 = 8.;
const COLORS: [[u8; 3]; 3] = [[0xE5, 0x4B, 0x4B], [0x6C, 0xC2, 0x4A], [0x4B, 0x8B, 0xE5]];
const WHITE: [u8; 3] = [0xF0, 0xF0, 0xF0];
const ACTIVE: [u8; 3] = [0xFF, 0xD2, 0x3E];
const AXES: [Vec3; 3] = [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];

pub struct Gizmo {
    tool: Tool,
    at: Vec3,
    /// How long an arrow is in the world.
    length: f32,
    /// It stays on the floor, as points do: no arrow up.
    flat: bool,
}

fn along(at: Vec3, by: &[(Vec3, f32)]) -> Vec3 {
    std::array::from_fn(|k| at[k] + by.iter().map(|(v, n)| v[k] * n).sum::<f32>())
}

impl Gizmo {
    /// None while what it is on is behind the camera.
    pub fn new(
        tool: Tool,
        camera: &Camera,
        size: [usize; 2],
        on: &Matrix,
        flat: bool,
    ) -> Option<Self> {
        if tool == Tool::Select || (flat && tool != Tool::Move) {
            return None;
        }
        let at = position_of(on);
        let [.., far] = camera.project(at, size)?;
        let pixel = 2. * far * (camera.fov.to_radians() / 2.).tan() / size[1].max(1) as f32;
        Some(Self {
            tool,
            at,
            length: pixel * SIZE,
            flat,
        })
    }

    /// How long an arrow is in the world.
    pub fn length(&self) -> f32 {
        self.length
    }

    fn handles(&self) -> Vec<(Handle, [u8; 3], Vec<Vec3>)> {
        let l = self.length;
        match self.tool {
            Tool::Select => Vec::new(),
            Tool::Move => {
                let mut out = Vec::new();
                for (i, axis) in AXES.iter().enumerate() {
                    if i == 1 && self.flat {
                        continue;
                    }
                    let side = AXES[(i + 1) % 3];
                    let tip = along(self.at, &[(*axis, l)]);
                    let barb = |s: f32| along(self.at, &[(*axis, l * 0.86), (side, l * s)]);
                    let line = vec![self.at, tip, barb(0.06), barb(-0.06), tip];
                    out.push((Handle::Axis(i), COLORS[i], line));
                }
                let corner = |x: f32, z: f32| along(self.at, &[(AXES[0], x * l), (AXES[2], z * l)]);
                let square = [
                    (0.12, 0.12),
                    (0.34, 0.12),
                    (0.34, 0.34),
                    (0.12, 0.34),
                    (0.12, 0.12),
                ];
                let square = square.map(|(x, z)| corner(x, z)).to_vec();
                out.push((Handle::Ground, WHITE, square));
                out
            }
            Tool::Turn => {
                let ring = (0..=48)
                    .map(|i| {
                        let a = i as f32 / 48. * std::f32::consts::TAU;
                        along(self.at, &[(AXES[0], a.cos() * l), (AXES[2], a.sin() * l)])
                    })
                    .collect();
                vec![(Handle::Turn, COLORS[1], ring)]
            }
            Tool::Scale => {
                let top = along(self.at, &[(AXES[1], l)]);
                let bar = |s: f32| along(top, &[(AXES[0], l * s)]);
                vec![(
                    Handle::Scale,
                    WHITE,
                    vec![self.at, top, bar(0.12), bar(-0.12)],
                )]
            }
        }
    }

    pub fn lines(&self, active: Option<Handle>) -> Vec<Line> {
        let mut out = Vec::new();
        for (handle, color, points) in self.handles() {
            for p in points.windows(2) {
                out.push(Line {
                    from: p[0],
                    to: p[1],
                    color: if active == Some(handle) {
                        ACTIVE
                    } else {
                        color
                    },
                    width: 3.,
                    on_top: true,
                });
            }
        }
        out
    }

    /// The handle at a pixel: the nearest within reach. Inside the square is on it.
    pub fn hit(&self, camera: &Camera, size: [usize; 2], x: f32, y: f32) -> Option<Handle> {
        let mut best: Option<(f32, Handle)> = None;
        for (handle, _, points) in self.handles() {
            let on_screen: Vec<[f32; 2]> = points
                .iter()
                .filter_map(|p| camera.project(*p, size).map(|[x, y, _]| [x, y]))
                .collect();
            let mut near = on_screen
                .windows(2)
                .map(|w| distance([x, y], w[0], w[1]))
                .fold(f32::MAX, f32::min);
            if handle == Handle::Ground && inside(&on_screen, [x, y]) {
                near = 0.;
            }
            if near <= REACH && best.is_none_or(|(b, _)| near < b) {
                best = Some((near, handle));
            }
        }
        best.map(|(_, h)| h)
    }
}

fn distance(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let d = [b[0] - a[0], b[1] - a[1]];
    let long = d[0] * d[0] + d[1] * d[1];
    let t = if long > 0. {
        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / long).clamp(0., 1.)
    } else {
        0.
    };
    (p[0] - a[0] - d[0] * t).hypot(p[1] - a[1] - d[1] * t)
}

/// Whether a corner list, whose last is its first, goes round a point.
fn inside(corners: &[[f32; 2]], p: [f32; 2]) -> bool {
    let side = |w: &[[f32; 2]]| {
        (w[1][0] - w[0][0]) * (p[1] - w[0][1]) - (w[1][1] - w[0][1]) * (p[0] - w[0][0]) > 0.
    };
    let mut sides = corners.windows(2).map(side);
    sides
        .next()
        .is_some_and(|first| corners.len() > 3 && sides.all(|s| s == first))
}

/// Where a ray meets the level at `height`; none when it goes along it or away, or meets it too far off to be meant.
pub fn on_ground(camera: &Camera, size: [usize; 2], [x, y]: [f32; 2], height: f32) -> Option<Vec3> {
    let ray = camera.ray(x, y, size);
    let t = (height - camera.eye[1]) / ray[1];
    (t.is_finite() && t > 0. && t < 20_000.).then(|| along(camera.eye, &[(ray, t)]))
}

/// How far along an axis the ray through a pixel comes nearest to it.
fn along_axis(
    camera: &Camera,
    size: [usize; 2],
    [x, y]: [f32; 2],
    at: Vec3,
    axis: Vec3,
) -> Option<f32> {
    let ray = camera.ray(x, y, size);
    let to = sub(at, camera.eye);
    let (rr, ra) = (dot(ray, ray), dot(ray, axis));
    let d = rr - ra * ra;
    // Looking along the axis nothing can be told.
    (d > rr * 1e-3).then(|| (ra * dot(ray, to) - rr * dot(axis, to)) / d)
}

/// What a thing at `start` becomes when a handle is dragged from a pixel to another. `step` keeps a turn to steps of
/// 15 degrees and a move to whole units.
pub fn drag(
    handle: Handle,
    camera: &Camera,
    size: [usize; 2],
    start: &Matrix,
    from: [f32; 2],
    to: [f32; 2],
    step: bool,
) -> Matrix {
    let at = position_of(start);
    let stepped = |v: f32, by: f32| if step { (v / by).round() * by } else { v };
    let mut m = *start;
    match handle {
        Handle::Axis(i) => {
            let far = |p| along_axis(camera, size, p, at, AXES[i]);
            if let (Some(a), Some(b)) = (far(from), far(to)) {
                m[12 + i] = stepped(at[i] + b - a, 1.);
            }
        }
        Handle::Ground => {
            let place = |p| on_ground(camera, size, p, at[1]);
            if let (Some(a), Some(b)) = (place(from), place(to)) {
                for k in [0, 2] {
                    m[12 + k] = stepped(at[k] + b[k] - a[k], 1.);
                }
            }
        }
        Handle::Turn => {
            let angle =
                |p| on_ground(camera, size, p, at[1]).map(|g| (at[2] - g[2]).atan2(g[0] - at[0]));
            if let (Some(a), Some(b)) = (angle(from), angle(to)) {
                let by = stepped((b - a).to_degrees(), 15.);
                m = multiply(&compose([0.; 3], by, 1.), start);
                m[12..15].copy_from_slice(&at);
            }
        }
        Handle::Scale => {
            let by = ((from[1] - to[1] + to[0] - from[0]) / 150.).exp();
            for axis in [0, 4, 8] {
                for v in &mut m[axis..axis + 3] {
                    *v *= by;
                }
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::matrix::{scale_of, yaw_of};

    const VIEW: [usize; 2] = [800, 600];

    fn camera() -> Camera {
        Camera {
            eye: [0., 20., 30.],
            yaw: 0.,
            pitch: -35.,
            fov: 60.,
        }
    }

    fn at(p: Vec3) -> [f32; 2] {
        let [x, y, _] = camera().project(p, VIEW).unwrap();
        [x, y]
    }

    #[test]
    fn a_thing_follows_the_mouse() {
        let start = compose([2., 1., 3.], 0., 1.);
        let go = |handle, from: Vec3, to: Vec3| {
            drag(handle, &camera(), VIEW, &start, at(from), at(to), false)
        };
        let near = |a: Vec3, b: Vec3| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.02);
        for i in 0..3 {
            let (mut from, mut to) = ([2., 1., 3.], [2., 1., 3.]);
            from[i] += 1.;
            to[i] += 4.;
            let mut wanted = [2., 1., 3.];
            wanted[i] += 3.;
            let m = go(Handle::Axis(i), from, to);
            assert!(near(position_of(&m), wanted), "{i}: {m:?}");
        }
        let m = go(Handle::Ground, [2., 1., 3.], [-4., 1., 8.]);
        assert!(near(position_of(&m), [-4., 1., 8.]));
        // From +X to -Z is a quarter to the left.
        let m = go(Handle::Turn, [5., 1., 3.], [2., 1., 0.]);
        assert!((yaw_of(&m) - 90.).abs() < 0.1 && near(position_of(&m), [2., 1., 3.]));
        let m = drag(
            Handle::Scale,
            &camera(),
            VIEW,
            &start,
            [0., 0.],
            [150., 0.],
            false,
        );
        assert!((scale_of(&m) - std::f32::consts::E).abs() < 1e-3);
    }

    #[test]
    fn handles_are_found_where_they_are_drawn() {
        let on = compose([2., 1., 3.], 0., 1.);
        let g = Gizmo::new(Tool::Move, &camera(), VIEW, &on, false).unwrap();
        let find = |p: Vec3| {
            let [x, y] = at(p);
            g.hit(&camera(), VIEW, x, y)
        };
        let l = g.length;
        assert_eq!(find([2. + l * 0.7, 1., 3.]), Some(Handle::Axis(0)));
        assert_eq!(find([2., 1. + l * 0.7, 3.]), Some(Handle::Axis(1)));
        assert_eq!(
            find([2. + l * 0.23, 1., 3. + l * 0.23]),
            Some(Handle::Ground)
        );
        assert_eq!(find([2. - l, 1., 3. - l]), None);
        let flat = Gizmo::new(Tool::Move, &camera(), VIEW, &on, true).unwrap();
        assert!(flat.lines(None).len() < g.lines(None).len());
        assert!(Gizmo::new(Tool::Turn, &camera(), VIEW, &on, true).is_none());
    }
}
