//! The lamps around the cube: what they are, where they may go, and how far their light reaches.

use crate::math::*;
use crate::shape::Shape;

pub const MAX_LIGHTS: usize = 6;
/// How far the floor is below the cube's centre.
pub const FLOOR: f32 = 1.02;
/// Lamps stay outside this distance from the cube's centre, so that they never end up inside it.
const NEAREST: f32 = 1.12;
/// How far lamps may go: sideways, lowest and highest.
pub const REACH: f32 = 4.0;
pub const LOWEST: f32 = -0.8;
pub const HIGHEST: f32 = 5.0;
/// Brightness is measured against a lamp at this distance.
const STANDARD: Vec3 = [-1.68, 4.0, 0.48];

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Light {
    pub on: bool,
    /// Red, green and blue, 0 to 1.
    pub colour: Vec3,
    /// 1 is a normal lamp.
    pub brightness: f32,
    /// From the cube's centre: right, up and towards the viewer, in cube sides.
    pub position: Vec3,
}

impl Default for Light {
    fn default() -> Self {
        Self::new([1.0, 1.0, 1.0], 1.0, STANDARD)
    }
}

impl Light {
    pub const fn new(colour: Vec3, brightness: f32, position: Vec3) -> Self {
        Self { on: true, colour, brightness, position }
    }

    /// Puts the lamp somewhere, or as near to it as it may go.
    pub fn move_to(&mut self, to: Vec3) {
        let mut p = [to[0].clamp(-REACH, REACH), to[1].clamp(LOWEST, HIGHEST), to[2].clamp(-REACH, REACH)];
        let away = length(p);
        if away < NEAREST {
            // Sideways and up only, so that it can't be pushed through the floor.
            p = if away < 1e-3 { [0.0, 1.0, 0.0] } else { scale(p, 1.0 / away) };
            p[1] = p[1].max(LOWEST / NEAREST);
            let side = (1.0 - p[1] * p[1]).max(0.0).sqrt();
            let flat = p[0].hypot(p[2]);
            if flat > 1e-3 {
                (p[0], p[2]) = (p[0] * side / flat, p[2] * side / flat);
            }
            p = scale(p, NEAREST);
        }
        self.position = p;
    }

    /// Colour times brightness; nothing when switched off.
    pub fn power(&self) -> Vec3 {
        scale(self.colour, if self.on { self.brightness } else { 0.0 })
    }

    /// The part of the floor where this lamp's light passes through the glass: centre x and z, then
    /// half the size in x and z.
    pub fn patch(&self, shape: Shape, turn: Quat, offset: Vec3, spill: Option<(Vec3, Vec3)>) -> [f32; 4] {
        const FAR: f32 = 7.0;
        let p = self.position;
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for i in 0..if spill.is_some() { 16 } else { 8 } {
            let size = shape.bounds();
            let corner = turn.rotate(std::array::from_fn(|k| if i & (1 << k) == 0 { -size[k] } else { size[k] }));
            let mut ray: Vec3 = std::array::from_fn(|k| corner[k] + offset[k] - p[k]);
            if let (8.., Some((a, b))) = (i, spill) {
                ray = std::array::from_fn(|k| if i & (1 << k) == 0 { a[k] } else { b[k] } - p[k]);
            }
            // Level with the lamp or above it, the shadow never ends.
            let t = if ray[1] < -0.05 { (-FLOOR - p[1]) / ray[1] } else { 100.0 };
            let along = (t * ray[0].hypot(ray[2])).max(1e-6);
            let t = t * (2.0 * FAR / along).min(1.0);
            for (k, axis) in [0, 2].into_iter().enumerate() {
                let at = (p[axis] + ray[axis] * t).clamp(-FAR, FAR);
                (low[k], high[k]) = (low[k].min(at), high[k].max(at));
            }
        }
        // Room at the sides for light that the water throws outwards.
        let half = |k: usize| ((high[k] - low[k]) * 0.5 * 1.3).max(0.3);
        [(low[0] + high[0]) * 0.5, (low[1] + high[1]) * 0.5, half(0), half(1)]
    }
}

/// The light that falls on the cube, compared with one normal white lamp in a normally lit room.
pub fn glow(lights: &[Light], ambient: f32) -> Vec3 {
    let mut sum = [0.5 * ambient; 3];
    for light in lights {
        let near = (length(STANDARD) / length(light.position)).powf(1.4);
        for (s, p) in sum.iter_mut().zip(light.power()) {
            *s += 0.5 * p * near.min(3.0);
        }
    }
    sum
}

/// Ready-made arrangements: name, room light and lamps.
pub fn presets() -> [(&'static str, f32, Vec<Light>); 4] {
    let l = Light::new;
    [
        ("Studio", 1.0, vec![Light::default()]),
        ("Sunset", 0.45, vec![l([1.0, 0.55, 0.22], 1.7, [-3.2, 1.5, -1.6]), l([0.55, 0.4, 1.0], 0.6, [2.6, 3.2, 1.4])]),
        (
            "Neon",
            0.2,
            vec![
                l([1.0, 0.12, 0.6], 0.8, [-2.0, 1.7, 0.2]),
                l([0.1, 0.85, 1.0], 0.75, [1.9, 1.8, -0.5]),
                l([0.45, 0.25, 1.0], 0.7, [0.1, 2.6, -2.0]),
            ],
        ),
        ("Moonlight", 0.22, vec![l([0.6, 0.75, 1.0], 1.2, [1.7, 3.0, -2.2])]),
    ]
}

/// Colours handed to newly added lamps, in turn.
pub const NEW_COLOURS: [Vec3; MAX_LIGHTS] =
    [[1.0, 0.45, 0.2], [0.2, 0.75, 1.0], [1.0, 0.25, 0.65], [0.4, 1.0, 0.5], [0.65, 0.4, 1.0], [1.0, 0.85, 0.35]];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lamps_stay_outside_the_cube_and_above_the_floor() {
        let mut rng = Rng::new(3);
        for _ in 0..2000 {
            let mut light = Light::default();
            light.move_to(std::array::from_fn(|_| rng.around() * 12.0));
            let p = light.position;
            assert!(length(p) > NEAREST - 1e-3 && p[1] >= LOWEST - 1e-3 && p[1] <= HIGHEST, "{p:?}");
            let patch = light.patch(Shape::Hourglass, Quat::turn([0.3, 0.4, 0.5]), [0.0; 3], None);
            assert!(patch.iter().all(|x| x.is_finite()) && patch[2] >= 0.3 && patch[2] < 10.0, "{patch:?}");
        }
        let mut light = Light::default();
        light.move_to([0.0; 3]);
        assert!(length(light.position) > 1.0);
    }

    #[test]
    fn a_normal_lamp_in_a_normal_room_gives_a_glow_of_one() {
        assert!(glow(&[Light::default()], 1.0).iter().all(|g| (g - 1.0).abs() < 1e-3));
        assert_eq!(glow(&[], 0.0), [0.0; 3]);
    }
}
