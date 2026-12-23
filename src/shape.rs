//! The glass vessels. Each is described by how far a point is from its inner wall, negative inside,
//! in the vessel's own axes: centre at the origin, one unit tall at most.
//!
//! All but the cube are turned, as if on a lathe, from a [`Profile`]: a few simple parts that flow into
//! each other. The same numbers go to the shaders through [`Shape::defines`], so a new vessel only
//! needs a line in [`Shape`] and an entry in [`Shape::spec`].

use crate::math::*;
use std::f32::consts::FRAC_PI_2;
use std::fmt::Write;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Shape {
    #[default]
    Cube,
    Sphere,
    Egg,
    Capsule,
    Cylinder,
    Cone,
    Donut,
    Hourglass,
    Bottle,
    Vase,
}

/// How thick the glass is.
pub const THICKNESS: f32 = 0.022;

/// A shape with its opening, if it is open. The opening is at the top, around the axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Vessel {
    pub shape: Shape,
    pub open: bool,
}

impl Vessel {
    pub fn new(shape: Shape, open: bool) -> Self {
        Self { shape, open: open && shape.mouth().is_some() }
    }

    /// Distance to the nearest glass or, through the opening, to the edge of the stream.
    #[inline]
    pub fn distance(self, p: Vec3) -> f32 {
        let closed = self.shape.distance(p);
        match self.shape.mouth() {
            Some((r, base)) if self.open => closed.min(((p[0] * p[0] + p[2] * p[2]).sqrt() - r).max(base - p[1])),
            _ => closed,
        }
    }

    pub fn outward(self, p: Vec3) -> Vec3 {
        outward(|p| self.distance(p), p)
    }

    /// In the column of space above and below the opening.
    pub fn in_mouth(self, p: Vec3) -> bool {
        self.open
            && self.shape.mouth().is_some_and(|(r, base)| {
                p[1] > base
                    && if self.shape.is_curved() { p[0].hypot(p[2]) < r } else { p[0].abs().max(p[2].abs()) < r }
            })
    }

    /// Has gone out through the opening.
    pub fn has_left(self, p: Vec3) -> bool {
        self.open && p[1] > 0.0 && (p[1] > 0.497 || self.shape.distance(p) > THICKNESS * 0.9)
    }
}

fn outward(distance: impl Fn(Vec3) -> f32, p: Vec3) -> Vec3 {
    const E: f32 = 1e-3;
    let slope: Vec3 = std::array::from_fn(|k| {
        let (mut a, mut b) = (p, p);
        (a[k], b[k]) = (a[k] + E, b[k] - E);
        distance(a) - distance(b)
    });
    let l = length(slope);
    if l < 1e-9 { [0.0, 1.0, 0.0] } else { scale(slope, 1.0 / l) }
}

/// A solid of revolution around the vertical axis. `shaders/optics.glsl` has the same functions.
#[derive(Clone, Copy, Debug)]
enum Part {
    /// A flat disc at height `y`, thickened by `thick` all round. A ball when `r` is 0.
    Disc { r: f32, y: f32, thick: f32 },
    /// A ring of round tube.
    Ring { r: f32, y: f32, thick: f32 },
    /// A cylinder with rounded edges.
    Tube { r: f32, low: f32, high: f32, round: f32 },
    /// Widest, `wide`, at height `y`, with a narrower round tip above.
    Egg { wide: f32, tip: f32, y: f32 },
    /// A cone standing on its base, thickened by `round` all round.
    Cone { r: f32, low: f32, high: f32, round: f32 },
}

impl Part {
    #[inline]
    fn distance(self, out: f32, up: f32) -> f32 {
        match self {
            Self::Disc { r, y, thick } => (out - r).max(0.0).hypot(up - y) - thick,
            Self::Ring { r, y, thick } => (out - r).hypot(up - y) - thick,
            Self::Tube { r, low, high, round } => {
                let x = out - (r - round);
                let y = (up - (low + high) * 0.5).abs() - ((high - low) * 0.5 - round);
                x.max(y).min(0.0) + x.max(0.0).hypot(y.max(0.0)) - round
            }
            Self::Egg { wide, tip, y } => {
                let (r, k, up) = (wide - tip, 3f32.sqrt(), up - y);
                let d = if up < 0.0 {
                    out.hypot(up) - r
                } else if k * (out + r) < up {
                    out.hypot(up - k * r)
                } else {
                    (out + r).hypot(up) - 2.0 * r
                };
                d - tip
            }
            Self::Cone { r, low, high, round } => {
                let (h, down) = (high - low, high - up);
                let t = ((out * r + down * h) / (r * r + h * h)).clamp(0.0, 1.0);
                let slope = (out - r * t).hypot(down - h * t);
                let base = (out - out.clamp(0.0, r)).hypot(down - h);
                let inside = out * h < down * r && down < h;
                slope.min(base) * if inside { -1.0 } else { 1.0 } - round
            }
        }
    }

    fn glsl(self) -> String {
        match self {
            Self::Disc { r, y, thick } => format!("disc(q,{r:?},{y:?},{thick:?})"),
            Self::Ring { r, y, thick } => format!("ring(q,{r:?},{y:?},{thick:?})"),
            Self::Tube { r, low, high, round } => format!("tube(q,{r:?},{low:?},{high:?},{round:?})"),
            Self::Egg { wide, tip, y } => format!("egg(q,{wide:?},{tip:?},{y:?})"),
            Self::Cone { r, low, high, round } => format!("cone(q,{r:?},{low:?},{high:?},{round:?})"),
        }
    }
}

/// The outline of a vessel.
struct Profile {
    first: Part,
    /// More parts, each with how softly it flows into the ones before.
    more: &'static [(Part, f32)],
    /// The lower half mirrors the upper half.
    mirrored: bool,
}

struct Spec {
    name: &'static str,
    profile: Profile,
    /// Largest distance from the axis, and largest height above or below the centre.
    size: [f32; 2],
    /// A ray can leave the glass and enter it again.
    hollows: bool,
    /// How near the camera stands, compared with the cube.
    closeness: f32,
    /// How much finer the grid is than for the cube, in quarters. Vessels with narrow parts need it,
    /// and hold little enough water to afford it.
    quarters: usize,
}

const fn turned(first: Part) -> Profile {
    Profile { first, more: &[], mirrored: false }
}

const SPHERE: Spec = Spec {
    name: "Sphere",
    profile: turned(Part::Disc { r: 0.0, y: 0.0, thick: 0.48 }),
    size: [0.48, 0.48],
    hollows: false,
    closeness: 0.92,
    quarters: 4,
};
const EGG: Spec = Spec {
    name: "Egg",
    profile: turned(Part::Egg { wide: 0.37, tip: 0.13, y: -0.088 }),
    size: [0.37, 0.459],
    hollows: false,
    closeness: 0.84,
    quarters: 4,
};
const CAPSULE: Spec = Spec {
    name: "Capsule",
    profile: turned(Part::Tube { r: 0.23, low: -0.48, high: 0.48, round: 0.23 }),
    size: [0.23, 0.48],
    hollows: false,
    closeness: 0.82,
    quarters: 5,
};
const CYLINDER: Spec = Spec {
    name: "Cylinder",
    profile: turned(Part::Tube { r: 0.34, low: -0.44, high: 0.44, round: 0.035 }),
    size: [0.34, 0.44],
    hollows: false,
    closeness: 0.9,
    quarters: 4,
};
const CONE: Spec = Spec {
    name: "Cone",
    profile: turned(Part::Cone { r: 0.36, low: -0.39, high: 0.38, round: 0.05 }),
    size: [0.41, 0.44],
    hollows: false,
    closeness: 0.88,
    quarters: 5,
};
const DONUT: Spec = Spec {
    name: "Donut",
    profile: turned(Part::Ring { r: 0.335, y: 0.0, thick: 0.145 }),
    size: [0.48, 0.145],
    hollows: true,
    closeness: 0.84,
    quarters: 5,
};
const HOURGLASS: Spec = Spec {
    name: "Hourglass",
    profile: Profile {
        first: Part::Disc { r: 0.09, y: 0.282, thick: 0.198 },
        more: &[(Part::Tube { r: 0.043, low: -0.282, high: 0.282, round: 0.0 }, 0.17)],
        mirrored: true,
    },
    size: [0.288, 0.48],
    hollows: true,
    closeness: 0.8,
    quarters: 5,
};
const BOTTLE: Spec = Spec {
    name: "Wine bottle",
    profile: Profile {
        first: Part::Tube { r: 0.185, low: -0.48, high: 0.07, round: 0.03 },
        more: &[(Part::Tube { r: 0.06, low: -0.2, high: 0.48, round: 0.015 }, 0.2)],
        mirrored: false,
    },
    size: [0.193, 0.48],
    hollows: true,
    closeness: 0.74,
    quarters: 6,
};
const VASE: Spec = Spec {
    name: "Vase",
    profile: Profile {
        first: Part::Disc { r: 0.1, y: -0.205, thick: 0.255 },
        more: &[
            (Part::Tube { r: 0.095, low: -0.2, high: 0.4, round: 0.0 }, 0.2),
            (Part::Tube { r: 0.215, low: 0.398, high: 0.465, round: 0.03 }, 0.17),
        ],
        mirrored: false,
    },
    size: [0.356, 0.48],
    hollows: true,
    closeness: 0.8,
    quarters: 5,
};

/// Joins two distances with a smooth crease `k` wide.
#[inline]
fn flow(a: f32, b: f32, k: f32) -> f32 {
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

impl Shape {
    /// In the same order as they are declared.
    pub const ALL: [Self; 10] = [
        Self::Cube,
        Self::Sphere,
        Self::Egg,
        Self::Capsule,
        Self::Cylinder,
        Self::Cone,
        Self::Donut,
        Self::Hourglass,
        Self::Bottle,
        Self::Vase,
    ];

    /// Nothing for the cube, which isn't turned.
    #[inline]
    fn spec(self) -> Option<&'static Spec> {
        Some(match self {
            Self::Cube => return None,
            Self::Sphere => &SPHERE,
            Self::Egg => &EGG,
            Self::Capsule => &CAPSULE,
            Self::Cylinder => &CYLINDER,
            Self::Cone => &CONE,
            Self::Donut => &DONUT,
            Self::Hourglass => &HOURGLASS,
            Self::Bottle => &BOTTLE,
            Self::Vase => &VASE,
        })
    }

    pub fn name(self) -> &'static str {
        self.spec().map_or("Cube", |s| s.name)
    }

    pub fn is_curved(self) -> bool {
        self != Self::Cube
    }

    /// Distance to the inner wall; negative inside.
    #[inline]
    pub fn distance(self, p: Vec3) -> f32 {
        let Some(Spec { profile, .. }) = self.spec() else {
            return p.iter().fold(f32::MIN, |m, x| m.max(x.abs())) - 0.5;
        };
        let out = (p[0] * p[0] + p[2] * p[2]).sqrt();
        let up = if profile.mirrored { p[1].abs() } else { p[1] };
        let first = profile.first.distance(out, up);
        profile.more.iter().fold(first, |d, (part, k)| flow(d, part.distance(out, up), *k))
    }

    /// Straight out of the nearest wall.
    pub fn outward(self, p: Vec3) -> Vec3 {
        outward(|p| self.distance(p), p)
    }

    /// Half the size of a box around the glass.
    pub fn bounds(self) -> Vec3 {
        self.spec().map_or([0.53; 3], |s| [s.size[0] + 0.03, s.size[1] + 0.03, s.size[0] + 0.03])
    }

    /// The opening at the top: its radius (half its width for the cube), and how far down it reaches.
    /// The donut has no end to open.
    pub fn mouth(self) -> Option<(f32, f32)> {
        Some(match self {
            Self::Cube => (0.4999, 0.499),
            Self::Sphere => (0.14, 0.4),
            Self::Egg => (0.1, 0.36),
            Self::Capsule => (0.1, 0.38),
            Self::Cylinder => (0.322, 0.4),
            Self::Cone => (0.075, 0.2),
            Self::Donut => return None,
            Self::Hourglass => (0.11, 0.4),
            Self::Bottle => (0.052, 0.42),
            Self::Vase => (0.195, 0.41),
        })
    }

    /// Where the source lets water in, at the closed end.
    pub fn source(self) -> (Vec3, f32) {
        let (spouts, width) = self.spouts();
        let low = spouts.into_iter().filter(|p| p[0] == 0.0 && p[2] == 0.0).min_by(|a, b| a[1].total_cmp(&b[1]));
        (low.unwrap_or_default(), width)
    }

    pub fn closeness(self) -> f32 {
        self.spec().map_or(1.0, |s| s.closeness)
    }

    /// How the vessel stands when it is upright. The donut stands on edge, facing the viewer.
    pub fn upright(self) -> Quat {
        match self {
            Self::Donut => Quat::turn([0.0, 0.5, 0.0]).mul(Quat::turn([FRAC_PI_2, 0.0, 0.0])),
            _ => Quat::turn([0.0, 0.62, 0.0]),
        }
    }

    /// Stands just as well on its other end.
    pub fn has_two_ends(self) -> bool {
        self == Self::Hourglass
    }

    /// Where water is stacked before it is let go: towards this side, given which way is up.
    pub fn stack_side(self, up: Vec3) -> Vec3 {
        if self == Self::Hourglass {
            return [0.0, up[1].signum(), 0.0];
        }
        // Up and to one side, so that it topples over.
        let across = if up[0].abs() < 0.8 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] };
        let side: Vec3 = std::array::from_fn(|k| across[k] - up[k] * dot(across, up));
        std::array::from_fn(|k| up[k] * 0.5 + side[k] / length(side))
    }

    /// Places with enough room around them for water to be poured in, and how wide the stream may be.
    pub fn spouts(self) -> (Vec<Vec3>, f32) {
        const N: usize = 25;
        let points: Vec<(Vec3, f32)> = (0..N * N * N)
            .map(|i| [i % N, i / N % N, i / N / N].map(|i| i as f32 / (N - 1) as f32 - 0.5))
            .map(|p| (p, -self.distance(p)))
            .collect();
        let deepest = points.iter().fold(0.0f32, |m, (_, d)| m.max(*d));
        let width = (deepest * 0.6).min(0.1);
        (points.into_iter().filter(|(_, d)| *d > width + 0.01).map(|(p, _)| p).collect(), width)
    }

    /// Cells per side for this vessel, where the cube would have `res`.
    pub fn grid(self, res: usize) -> usize {
        match self.spec() {
            Some(s) if s.quarters > 4 => (res * s.quarters / 4).next_multiple_of(4).min(80),
            _ => res,
        }
    }

    /// What the shaders need to know: which kind of tracing to use, and the profile.
    pub fn defines(self) -> String {
        let Some(Spec { profile, size, hollows, .. }) = self.spec() else {
            return "#define SHAPE 0\n#define MOUTH(p) (p.y>.499&&max(abs(p.x),abs(p.z))<.4999)\n".into();
        };
        let mut text = if self == Self::Sphere {
            format!("#define SHAPE 1\n#define RADIUS {:?}\n", size[0])
        } else {
            // One way in for simple vessels; up to three for those that a ray can cross repeatedly.
            format!("#define SHAPE 2\n#define PARTS {}\n", if *hollows { 3 } else { 1 })
        };
        let _ = match self.mouth() {
            Some((r, base)) => {
                writeln!(
                    text,
                    "#define MOUTH_R {r:?}\n#define MOUTH_LOW {base:?}\n#define MOUTH(p) (p.y>{base:?}&&length(p.xz)<MOUTH_R)"
                )
            }
            None => writeln!(text, "#define MOUTH_R 9.\n#define MOUTH_LOW 9.\n#define MOUTH(p) false"),
        };
        let mut formula = profile.first.glsl();
        for (part, k) in profile.more {
            formula = format!("flow({formula},{},{k:?})", part.glsl());
        }
        let up = if profile.mirrored { "abs(p.y)" } else { "p.y" };
        let _ = write!(text, "#define SIZE vec3({0:?},{1:?},{0:?})\n#define UP(p) {up}\n", size[0], size[1]);
        let _ = writeln!(text, "#define PROFILE(q) {formula}");
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_in_order() {
        assert!(Shape::ALL.iter().enumerate().all(|(i, s)| *s as usize == i));
    }

    #[test]
    fn hourglass_has_a_narrow_neck() {
        let width = |y: f32| {
            (0..500).map(|i| i as f32 * 1e-3).take_while(|&x| Shape::Hourglass.distance([x, y, 0.0]) < 0.0).last()
        };
        assert!(width(0.0).is_some_and(|w| w > 0.045 && w < 0.08));
    }

    /// The stated sizes fit snugly, the glass fits the grid, and no distance is overstated, since rays
    /// and particles take steps that long.
    #[test]
    fn sizes_and_distances_can_be_trusted() {
        for shape in Shape::ALL.into_iter().skip(1) {
            let size = shape.spec().unwrap().size;
            let (mut out, mut up, mut room) = (0.0f32, 0.0f32, 0);
            const N: usize = 160;
            let at = |i: usize| (i as f32 + 0.5) / N as f32 - 0.5;
            for i in 0..N * N * N {
                let p = [at(i % N), at(i / N % N), at(i / N / N)];
                let d = shape.distance(p);
                if d < 0.0 {
                    out = out.max(p[0].hypot(p[2]));
                    up = up.max(p[1].abs());
                    room += 1;
                }
                let next = [p[0] + 0.004, p[1] - 0.003, p[2] + 0.002];
                let moved = 0.0054;
                assert!((shape.distance(next) - d).abs() <= moved * 1.01, "{shape:?} at {p:?}");
            }
            println!(
                "{:12} radius {out:.3} height {up:.3} volume {:.3}",
                shape.name(),
                room as f32 / (N * N * N) as f32
            );
            assert!(out <= size[0] + 1e-3 && out > size[0] - 0.012, "{shape:?} {out}");
            assert!(up <= size[1] + 1e-3 && up > size[1] - 0.012, "{shape:?} {up}");
            assert!(size[0].max(size[1]) <= 0.4801);
            if let Some((r, base)) = shape.mouth() {
                // The opening cuts through the top and nothing else.
                assert!(
                    shape.distance([0.0, base, 0.0]) < -0.02 && shape.distance([r, base, 0.0]) < THICKNESS,
                    "{shape:?}"
                );
                assert!(shape.source().0[1] < 0.0);
            }
            let (spouts, width) = shape.spouts();
            assert!(!spouts.is_empty() && width > 0.03, "{shape:?}");
        }
    }
}
