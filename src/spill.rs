//! Water that has left the vessel. It falls freely through the room, runs down the outside of the
//! glass, splashes on the floor and drains away.

use crate::lights::FLOOR;
use crate::math::*;
use crate::shape::{THICKNESS, Vessel};
use rayon::prelude::*;

/// The part of the room where spilled water is drawn: lowest corner, cells per side, and their size.
pub const LOW: Vec3 = [-1.3, -FLOOR, -1.3];
pub const SIDES: [usize; 3] = [128, 100, 128];
pub const CELL: f32 = 2.6 / 128.0;
/// Thin streams are drawn fuller than they are, so that they don't fade before they reach the floor.
const FULLNESS: f32 = 2.6;

struct Drop {
    pos: Vec3,
    vel: Vec3,
    /// Seconds until it has drained away; endless until it lands.
    left: f32,
}

/// What the renderer needs: how full each cell is, and the box around everything wet.
pub struct Picture {
    pub cells: Vec<u8>,
    pub low: Vec3,
    pub high: Vec3,
}

/// The vessel as spilled water meets it.
#[derive(Clone, Copy)]
pub struct Obstacle {
    pub vessel: Vessel,
    pub turn: Quat,
    pub offset: Vec3,
}

#[derive(Default)]
pub struct Spill {
    drops: Vec<Drop>,
    a: Vec<f32>,
    b: Vec<f32>,
}

impl Spill {
    pub fn len(&self) -> usize {
        self.drops.len()
    }
    pub fn is_empty(&self) -> bool {
        self.drops.is_empty()
    }
    pub fn clear(&mut self) {
        self.drops.clear();
    }
    /// Adds water at a place in the room.
    pub fn add(&mut self, pos: Vec3, vel: Vec3) {
        self.drops.push(Drop { pos, vel, left: f32::INFINITY });
    }

    /// Moves everything on. Water that falls back in through the opening is handed to `caught`, as a
    /// place in the vessel's axes and a velocity in the room's.
    pub fn step(&mut self, dt: f32, gravity: f32, obstacle: Obstacle, most: usize, caught: &mut Vec<(Vec3, Vec3)>) {
        let Obstacle { vessel, turn, offset } = obstacle;
        if self.drops.len() > most {
            self.drops.drain(..self.drops.len() - most);
        }
        let (out, back) = (turn.to_mat(), turn.conj().to_mat());
        let floor = 0.5 * CELL - FLOOR;
        self.drops.par_iter_mut().with_min_len(2048).enumerate().for_each(|(i, p)| {
            p.vel[1] -= gravity * dt;
            p.pos = std::array::from_fn(|k| p.pos[k] + p.vel[k] * dt);
            let local = transform(&back, std::array::from_fn(|k| p.pos[k] - offset[k]));
            let gap = vessel.shape.distance(local) - THICKNESS;
            if gap < 0.0 && !vessel.in_mouth(local) {
                let n = transform(&out, vessel.shape.outward(local));
                let into = dot(p.vel, n).min(0.0);
                p.pos = std::array::from_fn(|k| p.pos[k] - n[k] * gap);
                p.vel = std::array::from_fn(|k| p.vel[k] - n[k] * into);
            }
            if p.pos[1] < floor {
                p.pos[1] = floor;
                if p.left == f32::INFINITY {
                    // Splash: a little bounce, and outward in a random direction.
                    let mut rng = Rng::new((p.pos[0].to_bits() ^ p.pos[2].to_bits().rotate_left(9)) ^ i as u32);
                    let (hit, way) = (-p.vel[1], rng.unit() * std::f32::consts::TAU);
                    let push = hit * 0.32 * rng.unit().sqrt();
                    p.vel = [
                        p.vel[0] * 0.5 + way.cos() * push,
                        hit * 0.3 * rng.unit().powi(3),
                        p.vel[2] * 0.5 + way.sin() * push,
                    ];
                    p.left = 0.7 + rng.unit() * 0.8;
                } else {
                    p.vel[1] = 0.0;
                    let rub = (-3.0 * dt).exp();
                    (p.vel[0], p.vel[2]) = (p.vel[0] * rub, p.vel[2] * rub);
                }
            }
            p.left -= dt;
        });
        self.drops.retain(|p| {
            let local = back_in(&back, offset, p.pos);
            if vessel.in_mouth(local) && vessel.shape.distance(local) < -0.004 && vessel.distance(local) < -0.004 {
                caught.push((local, p.vel));
                return false;
            }
            p.left > 0.0 && p.pos[0].abs() < 1.6 && p.pos[2].abs() < 1.6 && p.pos[1] < 1.6
        });
    }

    /// Draws the water into a grid. `full` is how many particles fill a unit cube. `lip` is water that
    /// is about to leave, which joins the stream to the vessel.
    pub fn picture(&mut self, full: f32, lip: &[Vec3]) -> Option<Picture> {
        if self.drops.is_empty() {
            return None;
        }
        let [nx, ny, nz] = SIDES;
        let plane = nx * ny;
        let at = |p: Vec3| -> Vec3 { std::array::from_fn(|k| (p[k] - LOW[k]) / CELL - 0.5) };
        // The cells that anything can reach, with room for the blur.
        let (mut low, mut high) = ([usize::MAX; 3], [0usize; 3]);
        let all = || self.drops.iter().map(|p| (p.pos, p.left)).chain(lip.iter().map(|p| (*p, 1.0)));
        for (pos, _) in all() {
            let g = at(pos);
            if (0..3).all(|k| g[k] > 0.0 && g[k] < (SIDES[k] - 1) as f32) || g[1] <= 0.0 {
                for k in 0..3 {
                    let c = g[k].clamp(0.0, (SIDES[k] - 1) as f32) as usize;
                    low[k] = low[k].min(c.saturating_sub(3));
                    high[k] = high[k].max((c + 5).min(SIDES[k]));
                }
            }
        }
        if low[0] == usize::MAX {
            return None;
        }
        self.a.clear();
        self.a.resize(plane * nz, 0.0);
        self.b.resize(plane * nz, 0.0);
        let share = FULLNESS / (full * CELL.powi(3));
        for (pos, left) in all() {
            let g = at(pos);
            let i = g.map(|x| x.floor() as isize);
            let f: Vec3 = std::array::from_fn(|k| g[k] - i[k] as f32);
            // Drying up: the last moments fade.
            let share = share * (left * 3.0).min(1.0);
            for c in 0..8 {
                let d = [c & 1, c >> 1 & 1, c >> 2];
                let cell: [isize; 3] = std::array::from_fn(|k| i[k] + d[k] as isize);
                // What would sink into the floor stays on it.
                let cell = [cell[0], cell[1].max(0), cell[2]];
                if (0..3).all(|k| cell[k] >= 0 && cell[k] < SIDES[k] as isize) {
                    let w: f32 = (0..3).map(|k| if d[k] == 1 { f[k] } else { 1.0 - f[k] }).product();
                    self.a[cell[0] as usize + (cell[1] as usize + cell[2] as usize * ny) * nx] += w * share;
                }
            }
        }
        self.a.par_iter_mut().with_min_len(1 << 14).for_each(|a| *a = a.min(1.15));
        for step in [1, nx, plane] {
            for _ in 0..2 {
                let a = &self.a;
                self.b.par_chunks_mut(plane).enumerate().for_each(|(z, b)| {
                    b.fill(0.0);
                    if z < low[2] || z >= high[2] {
                        return;
                    }
                    for y in low[1]..high[1] {
                        for x in low[0]..high[0] {
                            let (i, last) = match step {
                                1 => (x, nx - 1),
                                s if s == nx => (y, ny - 1),
                                _ => (z, nz - 1),
                            };
                            let c = x + (y + z * ny) * nx;
                            let below = a[if i == 0 { c } else { c - step }];
                            let above = a[if i == last { c } else { c + step }];
                            b[x + y * nx] = 0.5 * a[c] + 0.25 * (below + above);
                        }
                    }
                });
                std::mem::swap(&mut self.a, &mut self.b);
            }
        }
        let cells = self.a.par_iter().with_min_len(1 << 14).map(|a| (a * 204.0 + 0.5) as u8).collect();
        let edge = |c: [usize; 3]| std::array::from_fn(|k| LOW[k] + c[k] as f32 * CELL);
        Some(Picture { cells, low: edge(low), high: edge(high) })
    }
}

fn back_in(back: &Mat3, offset: Vec3, p: Vec3) -> Vec3 {
    transform(back, std::array::from_fn(|k| p[k] - offset[k]))
}
