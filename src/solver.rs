//! The water: a FLIP/PIC particle solver on a staggered grid that is fixed to the glass.
//!
//! The grid is a cube of side 1 with its centre at the origin. Curved vessels sit inside it, and each
//! cell and each cell face knows how much of it is open to water.
//! Each step moves the particles' velocities onto
//! the grid, solves for the pressure that keeps the water incompressible, and hands the change back
//! to the particles. Everything heavy runs on all cores through rayon, without unsafe code.

use crate::math::*;
use crate::shape::{Shape, Vessel};
use crate::spill::{Obstacle, Picture, Spill};
use rayon::prelude::*;

/// Particles per full grid cell.
const PER_CELL: f32 = 8.0;
const AIR: u8 = 0;
const WATER: u8 = 1;
const SOLID: u8 = 2;
/// Pressure sweeps per step. Each starts from the last step's answer, so this is plenty.
const SWEEPS: usize = 50;
/// How strongly round glass drags the water next to it along, and how deep that reaches.
const DRAG: f32 = 2.5;
const DRAG_DEPTH: f32 = 0.025;

#[derive(Clone, Copy, Default)]
struct Particle {
    pos: Vec3,
    vel: Vec3,
}

/// What a group of particles adds to one grid cell. Aligned so it moves in one vector register.
#[derive(Clone, Copy, Default)]
#[repr(align(32))]
struct Sum([f32; 8]); // momentum x y z, weight x y z, mass, unused

/// A group's private slab of the grid, added into the shared one afterwards.
#[derive(Default)]
struct Slab<T> {
    first: usize,
    planes: usize,
    cells: Vec<T>,
}

impl<T: Clone + Default> Slab<T> {
    fn reset(&mut self, first: usize, planes: usize, plane: usize) {
        (self.first, self.planes) = (first, planes);
        self.cells.clear();
        self.cells.resize(planes * plane, T::default());
    }
    fn plane(&self, z: usize, plane: usize) -> Option<&[T]> {
        let i = z.checked_sub(self.first)?;
        (i < self.planes).then(|| &self.cells[i * plane..][..plane])
    }
}

/// One water cell's equation: `p = (neighbours + rhs) * inv`.
struct Row {
    cell: u32,
    rhs: f32,
    inv: f32,
}

#[derive(Clone, Copy, Default)]
pub struct Forces {
    pub gravity: f32,
    /// 0 is water, 1 is honey.
    pub thickness: f32,
    /// Take the top off, so that water can pour out.
    pub open: bool,
    /// While it is open, how strongly water flows in at the other end, 0 to 1.
    pub source: f32,
}

/// Where the cube has got to at the end of a step.
#[derive(Clone, Copy)]
pub struct Pose {
    pub turn: Quat,
    pub offset: Vec3,
    pub velocity: Vec3,
}

pub struct Solver {
    vessel: Vessel,
    /// Particles that fill the vessel to the brim.
    full: f32,
    walls: Walls,
    /// Places where water can be poured in, and how wide the stream is.
    spouts: Vec<Vec3>,
    stream: f32,
    /// Bringing the water to the chosen level. Off while the vessel is open, unless the level was changed.
    levelling: bool,
    /// Water that has left the vessel.
    spill: Spill,
    caught: Vec<(Vec3, Vec3)>,
    res: usize,
    n: usize, // res plus a layer of solid cells on each side
    cell: f32,
    capacity: usize,
    target: usize,
    particles: Vec<Particle>,
    spare: Vec<Particle>,
    slabs: Vec<Slab<Sum>>,
    vel: Vec<Vec3>,
    old: Vec<Vec3>,
    weight: Vec<Vec3>,
    mass: Vec<f32>,
    kind: Vec<u8>,
    /// Water cell with no air next to it.
    inner: Vec<bool>,
    /// Pressure, split like a chessboard: each colour only ever reads the other one.
    pressure: [Vec<f32>; 2],
    rows: Vec<[Vec<Row>; 2]>,
    pose: Pose,
    spin: Vec3,
    age: usize,
    rng: Rng,
    field: Field,
}

impl Solver {
    /// `res` is the number of cells along the cube's side and must be even.
    pub fn new(shape: Shape, res: usize, level: f32, turn: Quat) -> Self {
        assert!(res.is_multiple_of(2) && res >= 8);
        let n = res + 2;
        let all = n * n * n;
        let vessel = Vessel::new(shape, false);
        let walls = Walls::new(vessel, res);
        let full = walls.volume * PER_CELL;
        let (spouts, stream) = shape.spouts();
        let mut s = Self {
            vessel,
            full,
            levelling: true,
            spill: Spill::default(),
            caught: Vec::new(),
            spouts,
            stream,
            res,
            n,
            cell: 1.0 / res as f32,
            capacity: (full * 0.9) as usize,
            target: 0,
            particles: Vec::new(),
            spare: Vec::new(),
            slabs: Vec::new(),
            vel: vec![[0.0; 3]; all],
            old: vec![[0.0; 3]; all],
            weight: vec![[0.0; 3]; all],
            mass: vec![0.0; all],
            kind: vec![SOLID; all],
            inner: vec![false; all],
            pressure: [vec![0.0; all / 2], vec![0.0; all / 2]],
            rows: (0..n).map(|_| Default::default()).collect(),
            pose: Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] },
            spin: [0.0; 3],
            age: 0,
            rng: Rng::new(7),
            field: Field::new(vessel, (res as f32 * 1.6).round() as usize),
            walls,
        };
        s.set_level(level);
        s.drop_water();
        s
    }

    pub fn shape(&self) -> Shape {
        self.vessel.shape
    }
    pub fn is_open(&self) -> bool {
        self.vessel.open
    }
    /// The water outside the vessel, if there is any.
    pub fn spilled(&mut self) -> Option<Picture> {
        let (vessel, pose) = (self.vessel, self.pose);
        let out = pose.turn.to_mat();
        let lip: Vec<Vec3> = if self.spill.is_empty() {
            Vec::new()
        } else {
            let near = self.particles.iter().filter(|p| p.pos[1] > 0.0 && vessel.in_mouth(p.pos));
            near.map(|p| transform(&out, p.pos)).map(|p| std::array::from_fn(|k| p[k] + pose.offset[k])).collect()
        };
        self.spill.picture(self.res.pow(3) as f32 * PER_CELL, &lip)
    }
    pub fn res(&self) -> usize {
        self.res
    }
    pub fn particle_count(&self) -> usize {
        self.particles.len()
    }
    /// The drawn water: an `m*m*m` grid of values that cross 0.5 at the surface.
    pub fn field(&self) -> (usize, &[f32]) {
        (self.field.m, &self.field.shown)
    }
    /// Root-mean-square particle speed, in cube sides per second.
    pub fn speed(&self) -> f32 {
        let sum: f32 = self.particles.par_iter().map(|p| dot(p.vel, p.vel)).sum();
        (sum / self.particles.len().max(1) as f32).sqrt()
    }

    /// How full the vessel should be, 0 to 0.9. Water is poured or drained to match.
    pub fn set_level(&mut self, level: f32) {
        let target = ((level * self.full) as usize).min(self.capacity);
        self.levelling |= target != self.target;
        self.target = target;
    }

    /// Stacks all the water against one side of the cube and lets go.
    pub fn drop_water(&mut self) {
        self.particles.clear();
        self.pressure.iter_mut().for_each(|p| p.fill(0.0));
        self.spill.clear();
        if self.vessel.shape.is_curved() {
            return self.drop_curved();
        }
        let share = self.target as f32 / (self.res.pow(3) as f32 * PER_CELL);
        let height = (share / 0.55).min(1.0);
        let width = if height < 1.0 { 0.55 } else { share };
        let up = self.pose.turn.conj().rotate([0.0, 1.0, 0.0]);
        let a = (0..3).max_by(|&i, &j| up[i].abs().total_cmp(&up[j].abs())).unwrap_or(1);
        let sign = up[a].signum();
        let d = self.cell / 2.0;
        let count = |x: f32| (x / d).round() as usize;
        for y in 0..count(height) + 1 {
            for x in 0..count(width) {
                for z in 0..count(1.0) {
                    if self.particles.len() >= self.target {
                        return;
                    }
                    let at = |i: usize| (i as f32 + 0.5) * d - 0.5;
                    let mut pos = [0.0; 3];
                    pos[a] = sign * at(y);
                    pos[(a + 1) % 3] = at(x);
                    pos[(a + 2) % 3] = at(z);
                    let pos = pos.map(|p| (p + self.rng.around() * d * 0.8).clamp(-0.499, 0.499));
                    self.particles.push(Particle { pos, vel: [0.0; 3] });
                }
            }
        }
    }

    /// Fills the vessel from one side.
    fn drop_curved(&mut self) {
        let up = self.pose.turn.conj().rotate([0.0, 1.0, 0.0]);
        let side = self.vessel.shape.stack_side(up);
        let d = self.cell / 2.0;
        let count = self.res * 2;
        for i in 0..count.pow(3) {
            let at = [i % count, i / count % count, i / count / count].map(|i| (i as f32 + 0.5) * d - 0.5);
            if self.vessel.shape.distance(at) < -0.1 * self.cell {
                let pos = at.map(|p| p + self.rng.around() * d * 0.8);
                self.particles.push(Particle { pos, vel: [0.0; 3] });
            }
        }
        self.particles.sort_by(|a, b| dot(b.pos, side).total_cmp(&dot(a.pos, side)));
        self.particles.truncate(self.target);
        let (vessel, wall) = (self.vessel, self.cell * 0.05);
        self.particles.iter_mut().for_each(|p| keep_inside(vessel, wall, p));
    }

    /// Advances by `dt` seconds while the cube moves to `to`, then updates the drawn field.
    pub fn tick(&mut self, dt: f32, to: Pose, forces: Forces) {
        // Two half steps when the water moves many cells at once.
        let cells = self.speed() * 2.2 * dt * self.res as f32;
        let steps = if cells > 4.0 || dt > 0.0345 { 2 } else { 1 };
        let from = self.pose;
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            let pose = Pose {
                turn: from.turn.blend(to.turn, t),
                offset: std::array::from_fn(|k| from.offset[k] + (to.offset[k] - from.offset[k]) * t),
                velocity: std::array::from_fn(|k| from.velocity[k] + (to.velocity[k] - from.velocity[k]) * t),
            };
            self.step(dt / steps as f32, pose, forces);
        }
        self.field.update(&self.particles, self.res, &self.inner);
    }

    /// Takes the top off or puts it back.
    fn set_open(&mut self, open: bool) {
        let vessel = Vessel::new(self.vessel.shape, open);
        if vessel == self.vessel {
            return;
        }
        self.vessel = vessel;
        self.levelling = !vessel.open;
        self.walls = Walls::new(vessel, self.res);
        self.field.set_vessel(vessel);
    }

    /// Moves the spill on, takes back what falls in again, and then hands over particles that have
    /// just gone out through the opening. Those have already moved in this step.
    fn spill_over(&mut self, dt: f32, gravity: f32) {
        let (vessel, pose) = (self.vessel, self.pose);
        let (out, back, swing) = (pose.turn.to_mat(), pose.turn.conj().to_mat(), skew(self.spin));
        let spill = &mut self.spill;
        if !spill.is_empty() {
            self.caught.clear();
            let obstacle = Obstacle { vessel, turn: pose.turn, offset: pose.offset };
            let most = (self.res.pow(3) as f32 * PER_CELL * 0.5) as usize;
            spill.step(dt, gravity, obstacle, most, &mut self.caught);
            for (pos, vel) in self.caught.drain(..) {
                let vel = transform(&back, std::array::from_fn(|k| vel[k] - pose.velocity[k]));
                let turning = transform(&swing, pos);
                self.particles.push(Particle { pos, vel: std::array::from_fn(|k| vel[k] - turning[k]) });
            }
        }
        if !vessel.open {
            return;
        }
        self.particles.retain(|p| {
            let gone = vessel.has_left(p.pos);
            if gone {
                let (pos, turning) = (transform(&out, p.pos), transform(&swing, p.pos));
                let vel = transform(&out, std::array::from_fn(|k| p.vel[k] + turning[k]));
                spill.add(
                    std::array::from_fn(|k| pos[k] + pose.offset[k]),
                    std::array::from_fn(|k| vel[k] + pose.velocity[k]),
                );
            }
            !gone
        });
    }

    fn step(&mut self, dt: f32, pose: Pose, forces: Forces) {
        self.set_open(forces.open);
        self.pour_or_drain(dt, forces.source);
        if self.age.is_multiple_of(4) {
            self.sort();
        }
        self.age += 1;
        self.move_frame(dt, pose, forces);
        self.particles_to_grid();
        if forces.thickness > 0.02 {
            for _ in 0..1 + (forces.thickness * 3.0) as usize {
                self.smooth(forces.thickness * 0.8);
            }
        }
        self.project(dt);
        self.grid_to_particles(dt, forces.thickness);
        self.spill_over(dt, forces.gravity);
    }

    fn pour_or_drain(&mut self, dt: f32, source: f32) {
        let full = self.full;
        let have = self.particles.len();
        if self.vessel.open && !self.levelling {
            let ((at, width), brim) = (self.vessel.shape.source(), (full * 1.12) as usize);
            let unit = self.res.pow(3) as f32 * PER_CELL;
            // Part of a particle is made up by chance, so that a weak source still flows.
            let flow = source * (full * 0.5).min(unit * 0.12) * dt + self.rng.unit();
            for _ in 0..(flow as usize).min(brim.saturating_sub(have)) {
                let r = self.rng.in_ball();
                let pos = std::array::from_fn(|k| at[k] + r[k] * width);
                self.particles.push(Particle { pos, vel: [0.0, 1.2, 0.0] });
            }
            return;
        }
        if have == self.target {
            self.levelling = false;
        }
        if have > self.target {
            for _ in 0..(have - self.target).min((full * 0.55 * dt).ceil() as usize) {
                let i = (self.rng.unit() * self.particles.len() as f32) as usize;
                self.particles.swap_remove(i.min(self.particles.len() - 1));
            }
        } else if have < self.target {
            // A stream from whichever part is on top.
            let up = self.pose.turn.conj().rotate([0.0, 1.0, 0.0]);
            let highest = self.spouts.iter().max_by(|a, b| dot(**a, up).total_cmp(&dot(**b, up)));
            let spout = highest.copied().unwrap_or_default();
            let width = self.stream;
            for _ in 0..(self.target - have).min((full * 0.28 * dt).ceil() as usize) {
                let r = self.rng.in_ball();
                self.particles
                    .push(Particle { pos: std::array::from_fn(|k| spout[k] + r[k] * width), vel: scale(up, -2.6) });
            }
        }
    }

    /// Reorders particles by cell, so that neighbours sit together in memory and each group of
    /// particles only touches a few planes of the grid.
    fn sort(&mut self) {
        let (n, k, b) = (self.n, self.res as f32, self.res as f32 * 0.5 + 1.0);
        let cell = |p: &Particle| {
            let [x, y, z] = p.pos.map(|v| (v * k + b) as usize);
            x + (y + z * n) * n
        };
        let mut at = vec![0u32; n * n * n + 1];
        for p in &self.particles {
            at[cell(p) + 1] += 1;
        }
        for c in 1..at.len() {
            at[c] += at[c - 1];
        }
        self.spare.clear();
        self.spare.resize(self.particles.len(), Particle::default());
        for p in &self.particles {
            let slot = &mut at[cell(p)];
            self.spare[*slot as usize] = *p;
            *slot += 1;
        }
        std::mem::swap(&mut self.particles, &mut self.spare);
    }

    /// The grid turns with the cube. So every velocity is taken to the still room (add the old
    /// spin), turned into the cube's new axes, given gravity, and brought back (subtract the new
    /// spin). That yields the centrifugal, Coriolis and Euler forces exactly.
    fn move_frame(&mut self, dt: f32, pose: Pose, forces: Forces) {
        let change = self.pose.turn.conj().mul(pose.turn).unit();
        let mut spin = scale(change.to_turn(), 1.0 / dt);
        let speed = length(spin);
        if speed > 12.0 {
            spin = scale(spin, 12.0 / speed);
        }
        let turn = change.conj().to_mat();
        let (was, now) = (mat_mul(&turn, &skew(self.spin)), skew(spin));
        let offset: Mat3 = std::array::from_fn(|i| std::array::from_fn(|j| was[i][j] - now[i][j]));
        let push = pose.turn.conj().rotate(std::array::from_fn(|k| {
            self.pose.velocity[k] - pose.velocity[k] - if k == 1 { forces.gravity * dt } else { 0.0 }
        }));
        let drag = (-dt * (0.2 + forces.thickness.powi(2) * 3.0)).exp();
        (self.pose, self.spin) = (pose, spin);
        self.particles.par_iter_mut().with_min_len(4096).for_each(|p| {
            let (a, b) = (transform(&turn, p.vel), transform(&offset, p.pos));
            p.vel = std::array::from_fn(|k| (a[k] + b[k]) * drag + push[k]);
        });
    }

    fn particles_to_grid(&mut self) {
        let (n, res) = (self.n, self.res);
        let plane = n * n;
        let k = res as f32;
        let group = self.particles.len().div_ceil(rayon::current_num_threads() * 2).max(2048);
        self.slabs.resize_with(self.particles.len().div_ceil(group), Default::default);
        self.slabs.par_iter_mut().zip(self.particles.par_chunks(group)).for_each(|(slab, group)| {
            let (lo, hi) = group.iter().fold((1.0f32, -1.0f32), |(l, h), p| (l.min(p.pos[2]), h.max(p.pos[2])));
            let first = ((lo + 0.5) * k + 0.5) as usize;
            let last = ((hi + 0.5) * k + 1.0) as usize + 1;
            slab.reset(first, (last + 1).min(n) - first, plane);
            for p in group {
                let on_faces = p.pos.map(|x| (x + 0.5) * k + 1.0); // a cell's lower face is a whole number
                let on_centres = on_faces.map(|x| x - 0.5);
                for axis in 0..3 {
                    let mut at = on_centres;
                    at[axis] = on_faces[axis];
                    let (c, w) = corners(at, n);
                    let c = c - first * plane;
                    for (o, w) in offsets(n).into_iter().zip(w) {
                        let s = &mut slab.cells[c + o].0;
                        s[axis] += w * p.vel[axis];
                        s[axis + 3] += w;
                    }
                }
                mirrored(on_centres, 1, res, n, |c, w| slab.cells[c - first * plane].0[6] += w);
            }
        });
        let (slabs, walls, open) = (&self.slabs, &self.walls, self.vessel.open);
        self.vel
            .par_chunks_mut(plane)
            .zip(self.old.par_chunks_mut(plane))
            .zip(self.weight.par_chunks_mut(plane))
            .zip(self.mass.par_chunks_mut(plane))
            .enumerate()
            .for_each_init(
                || vec![Sum::default(); plane],
                |total, (z, (((vel, old), weight), mass))| {
                    total.fill(Sum::default());
                    for part in slabs.iter().filter_map(|s| s.plane(z, plane)) {
                        for (t, p) in total.iter_mut().zip(part) {
                            for (t, p) in t.0.iter_mut().zip(p.0) {
                                *t += p;
                            }
                        }
                    }
                    for (c, Sum(s)) in total.iter().enumerate() {
                        let at = [c % n, c / n, z];
                        weight[c] = [s[3], s[4], s[5]];
                        old[c] = std::array::from_fn(|a| if s[a + 3] > 1e-6 { s[a] / s[a + 3] } else { 0.0 });
                        vel[c] = std::array::from_fn(|a| {
                            if walls.curved.is_none() && (at[a] <= 1 || (at[a] == n - 1 && !(open && a == 1))) {
                                0.0
                            } else {
                                old[c][a]
                            }
                        });
                        mass[c] = s[6] / PER_CELL * walls.curved.as_ref().map_or(1.0, |w| w.per_room[z * plane + c]);
                    }
                },
            );
    }

    /// Extra viscosity for thick liquids.
    fn smooth(&mut self, amount: f32) {
        let (n, plane) = (self.n, self.n * self.n);
        let from = self.vel.clone();
        let weight = &self.weight;
        self.vel.par_chunks_mut(plane).enumerate().skip(1).take(n - 2).for_each(|(z, vel)| {
            for y in 1..n - 1 {
                for x in 1..n - 1 {
                    let c = x + (y + z * n) * n;
                    for a in 0..3 {
                        if weight[c][a] <= 0.0 || [x, y, z][a] == 1 || !self.walls.is_open(c, a) {
                            continue;
                        }
                        let (mut sum, mut count) = (0.0, 0.0);
                        for o in [c - 1, c + 1, c - n, c + n, c - plane, c + plane] {
                            if weight[o][a] > 0.0 {
                                sum += from[o][a];
                                count += 1.0;
                            }
                        }
                        if count > 0.0 {
                            vel[c - z * plane][a] += amount * (sum / count - from[c][a]);
                        }
                    }
                }
            }
        });
    }

    /// Makes the flow incompressible: solves for pressure in the water cells and subtracts its
    /// gradient. The free surface sits between cell centres (ghost fluid), so still water lies flat
    /// even when the cube is tilted.
    fn project(&mut self, dt: f32) {
        let (n, plane) = (self.n, self.n * self.n);
        let steps = [1, n, plane];
        let curved = self.walls.curved.as_ref();
        let edge = |x: usize| x == 0 || x == n - 1;
        let topless = self.vessel.open;
        let solid = |c: usize, [x, y, z]: [usize; 3]| match curved {
            Some(w) => w.solid[c],
            None => edge(x) || edge(z) || y == 0 || (y == n - 1 && !topless),
        };
        // Share of a cell's lower face on one axis that is open to water.
        let open = |c: usize, a: usize| curved.map_or(1.0, |w| w.open[c][a]);
        let mass = &self.mass;
        // A thin spot under the surface is still water, or it would linger as a bubble.
        let submerged = |c: usize, at: [usize; 3]| {
            mass[c] > 0.15
                && (0..3).all(|a| {
                    let o = steps[a];
                    let (mut low, mut high) = (at, at);
                    (low[a], high[a]) = (at[a] - 1, at[a] + 1);
                    (solid(c - o, low) || mass[c - o] > 0.3) && (solid(c + o, high) || mass[c + o] > 0.3)
                })
        };
        self.kind.par_chunks_mut(plane).enumerate().for_each(|(z, kind)| {
            for (i, kind) in kind.iter_mut().enumerate() {
                *kind = if solid(z * plane + i, [i % n, i / n, z]) {
                    SOLID
                } else if mass[z * plane + i] > 0.5 || submerged(z * plane + i, [i % n, i / n, z]) {
                    WATER
                } else {
                    AIR
                };
            }
        });
        let (kind, vel) = (&self.kind, &self.vel);
        // How far from water cell c to air cell a the surface lies.
        let theta = |c: usize, a: usize| ((mass[c] - 0.5) / (mass[c] - mass[a] + 1e-6)).clamp(0.15, 1.0);

        self.rows.par_iter_mut().zip(self.inner.par_chunks_mut(plane)).enumerate().for_each(|(z, (rows, inner))| {
            rows.iter_mut().for_each(Vec::clear);
            #[allow(clippy::needless_range_loop)]
            for i in 0..plane {
                let c = z * plane + i;
                inner[i] = false;
                if kind[c] != WATER {
                    continue;
                }
                let (mut sum, mut enclosed, mut div) = (0.0, true, 0.0);
                for (a, o) in steps.into_iter().enumerate() {
                    let (low, high) = (open(c, a), open(c + o, a));
                    div += high * vel[c + o][a] - low * vel[c][a];
                    for (next, share) in [(c - o, low), (c + o, high)] {
                        match kind[next] {
                            WATER => sum += share,
                            AIR if share > 0.0 => {
                                sum += share / theta(c, next);
                                enclosed = false;
                            }
                            _ => {}
                        }
                    }
                }
                // Crowded cells push outward and thin ones pull in, which keeps the volume constant.
                let excess = mass[c] - 1.0;
                if excess > 0.0 || enclosed {
                    div -= excess.clamp(-0.5, 0.6) * self.cell / dt * 0.12 * curved.map_or(1.0, |w| w.room[c]);
                }
                inner[i] = enclosed;
                let colour = (i % n + i / n + z) & 1;
                rows[colour].push(Row { cell: c as u32, rhs: -div, inv: if sum > 1e-3 { 1.0 / sum } else { 0.0 } });
            }
        });

        // Cells that stopped being water lose their pressure.
        for (colour, p) in self.pressure.iter_mut().enumerate() {
            p.par_chunks_mut(plane / 2).enumerate().for_each(|(z, p)| {
                for (i, p) in p.iter_mut().enumerate() {
                    let y = i / (n / 2);
                    if kind[z * plane + 2 * i + ((colour + y + z) & 1)] != WATER {
                        *p = 0.0;
                    }
                }
            });
        }

        let relax = 2.0 / (1.0 + 2.8 / self.res as f32);
        let [red, black] = &mut self.pressure;
        for sweep in 0..SWEEPS * 2 {
            let colour = sweep & 1;
            let (mine, other) = if colour == 0 { (&mut *red, &*black) } else { (&mut *black, &*red) };
            mine.par_chunks_mut(plane / 2).zip(&self.rows).enumerate().for_each(|(z, (mine, rows))| {
                for row in &rows[colour] {
                    let c = row.cell as usize;
                    let sum = if let Some(walls) = curved {
                        let (low, open) = (walls.open[c], &walls.open);
                        low[0] * other[(c - 1) >> 1]
                            + open[c + 1][0] * other[(c + 1) >> 1]
                            + low[1] * other[(c - n) >> 1]
                            + open[c + n][1] * other[(c + n) >> 1]
                            + low[2] * other[(c - plane) >> 1]
                            + open[c + plane][2] * other[(c + plane) >> 1]
                    } else {
                        other[(c - 1) >> 1]
                            + other[(c + 1) >> 1]
                            + other[(c - n) >> 1]
                            + other[(c + n) >> 1]
                            + other[(c - plane) >> 1]
                            + other[(c + plane) >> 1]
                    };
                    let p = &mut mine[(c >> 1) - z * plane / 2];
                    *p += relax * ((sum + row.rhs) * row.inv - *p);
                }
            });
        }

        let pressure = &self.pressure;
        self.vel.par_chunks_mut(plane).enumerate().skip(1).for_each(|(z, vel)| {
            for (i, vel) in vel.iter_mut().enumerate() {
                let c = z * plane + i;
                let colour = (i % n + i / n + z) & 1;
                for (a, o) in steps.into_iter().enumerate() {
                    if [i % n, i / n, z][a] == 0 {
                        continue;
                    }
                    let b = c - o;
                    match (kind[b], kind[c]) {
                        (SOLID, _) | (_, SOLID) => vel[a] = 0.0,
                        (WATER, WATER) => vel[a] -= pressure[colour][c >> 1] - pressure[1 - colour][b >> 1],
                        (AIR, WATER) => vel[a] -= pressure[colour][c >> 1] / theta(c, b),
                        (WATER, AIR) => vel[a] += pressure[1 - colour][b >> 1] / theta(b, c),
                        _ => {}
                    }
                }
            }
        });
    }

    /// Gives each particle the grid's change in velocity (FLIP) blended with a little of the smooth
    /// grid velocity itself (PIC), which is what calms the surface. Then moves it.
    fn grid_to_particles(&mut self, dt: f32, thickness: f32) {
        let (n, k, cell, age) = (self.n, self.res as f32, self.cell, self.age);
        let steps = [1, n, n * n];
        let (vel, old, mass, kind, inner) = (&self.vel, &self.old, &self.mass, &self.kind, &self.inner);
        let flip = (1.0 - dt * (2.6 + thickness * 60.0)).max(0.0);
        let (vessel, walls) = (self.vessel, &self.walls);
        let shape = vessel.shape;
        let gap = cell * 0.05;
        let grip = (-DRAG * dt).exp();
        let wall = 0.5 - gap;
        let top = 6.0 * cell / dt;
        self.particles.par_chunks_mut(4096).enumerate().for_each(|(i, group)| {
            let mut rng = Rng::new((i + age * 4099) as u32 + 1);
            for p in group {
                let on_faces = p.pos.map(|x| (x + 0.5) * k + 1.0);
                let on_centres = on_faces.map(|x| x - 0.5);
                for axis in 0..3 {
                    let mut at = on_centres;
                    at[axis] = on_faces[axis];
                    let (c, w) = corners(at, n);
                    let (mut new, mut was) = (0.0, 0.0);
                    if let Some(walls) = &walls.curved {
                        // Faces buried in the glass know nothing about the water.
                        let mut total = 1e-6;
                        for (o, w) in offsets(n).into_iter().zip(w) {
                            if walls.open[c + o][axis] > 0.0 {
                                new += w * vel[c + o][axis];
                                was += w * old[c + o][axis];
                                total += w;
                            }
                        }
                        (new, was) = (new / total, was / total);
                    } else {
                        for (o, w) in offsets(n).into_iter().zip(w) {
                            new += w * vel[c + o][axis];
                            was += w * old[c + o][axis];
                        }
                    }
                    p.vel[axis] = new + flip * (p.vel[axis] - was);
                }
                let speed = length(p.vel);
                if speed > top {
                    p.vel = scale(p.vel, top / speed);
                }
                if shape.is_curved() {
                    slide(vessel, gap, p, dt);
                    // Round glass has no corners to push the water along, so let it drag a little.
                    if vessel.distance(p.pos) > -DRAG_DEPTH {
                        p.vel = scale(p.vel, grip);
                    }
                } else {
                    for a in 0..3 {
                        let x = p.pos[a] + p.vel[a] * dt;
                        let end = if a == 1 && vessel.open { 1.0 } else { wall };
                        p.pos[a] = x.clamp(-wall, end);
                        if x != p.pos[a] && x * p.vel[a] > 0.0 {
                            p.vel[a] = 0.0;
                        }
                    }
                }

                if vessel.has_left(p.pos) {
                    continue;
                }

                // Numerical drift lets particles bunch up: nudge them toward emptier cells.
                let [x, y, z] = p.pos.map(|x| ((x + 0.5) * k + 1.0) as usize);
                let c = x + (y + z * n) * n;
                let here = mass[c];
                if kind[c] != WATER || (here < 1.15 && !inner[c]) {
                    continue;
                }
                let jitter = ((here - 1.15) * 0.25).clamp(0.0, 0.35) * cell;
                let strength = (0.12 / here).min(0.12) * cell;
                for (a, o) in steps.into_iter().enumerate() {
                    let look = |c: usize| if kind[c] == SOLID { here } else { mass[c] };
                    let push = ((look(c - o) - look(c + o)) * strength).clamp(-0.25 * cell, 0.25 * cell);
                    p.pos[a] = (p.pos[a] + push + rng.around() * jitter).clamp(-wall, wall);
                }
                if shape.is_curved() {
                    keep_inside(vessel, gap, p);
                }
            }
        });
    }
}

/// How the glass cuts through the grid.
struct Walls {
    /// Room for water, in cells.
    volume: f32,
    /// Nothing for the cube, whose walls lie exactly between cells.
    curved: Option<CurvedWalls>,
}

struct CurvedWalls {
    /// Share of each cell's lower faces that is open to water.
    open: Vec<Vec3>,
    /// Share of each cell that is inside the glass.
    room: Vec<f32>,
    /// Turns the mass that lands in a cell into how full it is.
    per_room: Vec<f32>,
    /// Cells too deep in the glass to hold water.
    solid: Vec<bool>,
}

impl Walls {
    fn new(vessel: Vessel, res: usize) -> Self {
        if !vessel.shape.is_curved() {
            return Self { volume: res.pow(3) as f32, curved: None };
        }
        let n = res + 2;
        let h = 1.0 / res as f32;
        // The position of a cell's lower corner.
        let corner = |c: usize| [c % n, c / n % n, c / n / n].map(|i| (i as f32 - 1.0) * h - 0.5);
        let middle = |c: usize| corner(c).map(|x| x + 0.5 * h);
        const S: usize = 4;
        let sub = |i: usize| (i as f32 + 0.5) / S as f32;
        let inside = |p: Vec3| (0.5 - vessel.distance(p) * S as f32 / h).clamp(0.0, 1.0);
        let room: Vec<f32> = (0..n * n * n)
            .into_par_iter()
            .map(|c| {
                let deep = vessel.distance(middle(c));
                if deep.abs() > h {
                    return if deep < 0.0 { 1.0 } else { 0.0 };
                }
                let low = corner(c);
                let part = |i: usize| {
                    let at = [i % S, i / S % S, i / S / S].map(sub);
                    inside(std::array::from_fn(|k| low[k] + at[k] * h))
                };
                (0..S * S * S).map(part).sum::<f32>() / (S * S * S) as f32
            })
            .collect();
        let solid: Vec<bool> = room.iter().map(|&r| r < 0.12).collect();
        let open = (0..n * n * n)
            .into_par_iter()
            .map(|c| {
                std::array::from_fn(|a| {
                    let below = c.checked_sub([1, n, n * n][a]);
                    if solid[c] || below.is_none_or(|b| solid[b]) {
                        return 0.0;
                    }
                    let low = corner(c);
                    let part = |i: usize| {
                        let mut p = low;
                        p[(a + 1) % 3] += sub(i % S) * h;
                        p[(a + 2) % 3] += sub(i / S) * h;
                        inside(p)
                    };
                    let share = (0..S * S).map(part).sum::<f32>() / (S * S) as f32;
                    if share < 0.02 { 0.0 } else { share }
                })
            })
            .collect();
        let per_room = coverage(vessel, res, 1).into_iter().map(|f| if f > 0.05 { 1.0 / f } else { 0.0 }).collect();
        Self { volume: room.iter().sum(), curved: Some(CurvedWalls { open, room, per_room, solid }) }
    }

    fn is_open(&self, c: usize, axis: usize) -> bool {
        self.curved.as_ref().is_none_or(|w| w.open[c][axis] > 0.0)
    }
}

/// How full each cell looks when the whole vessel is evenly full of particles. Near curved glass a
/// cell collects less, since nothing arrives from inside the wall. `pad` adds cells on every side.
fn coverage(vessel: Vessel, res: usize, pad: usize) -> Vec<f32> {
    let n = res + 2 * pad;
    let h = 1.0 / res as f32;
    const S: usize = 6;
    // Samples across the two cells that a particle's mass can reach, with their shares.
    let samples: [(f32, f32); S] = std::array::from_fn(|i| {
        let t = (i as f32 + 0.5) / S as f32 * 2.0 - 1.0;
        (t * h, (1.0 - t.abs()) * 2.0 / S as f32)
    });
    (0..n * n * n)
        .into_par_iter()
        .map(|c| {
            let at = [c % n, c / n % n, c / n / n].map(|i| (i as f32 - pad as f32 + 0.5) * h - 0.5);
            let deep = vessel.distance(at);
            if deep.abs() > 1.8 * h {
                return if deep < 0.0 { 1.0 } else { 0.0 };
            }
            let mut sum = 0.0;
            for (z, fz) in samples {
                for (y, fy) in samples {
                    for (x, fx) in samples {
                        let d = vessel.distance([at[0] + x, at[1] + y, at[2] + z]);
                        sum += fx * fy * fz * (0.5 - d * 3.0 / h).clamp(0.0, 1.0);
                    }
                }
            }
            sum
        })
        .collect()
}

/// Moves a particle along curved glass. Steps are never longer than the distance to the wall, so
/// that nothing jumps through the glass from one bulb to the other.
fn slide(vessel: Vessel, gap: f32, p: &mut Particle, dt: f32) {
    let mut left = dt;
    for _ in 0..12 {
        let speed = length(p.vel);
        let room = -vessel.distance(p.pos);
        if speed * left < room - gap {
            p.pos = std::array::from_fn(|k| p.pos[k] + p.vel[k] * left);
            return;
        }
        let t = (room.max(gap * 6.0) / speed.max(1e-6)).min(left);
        p.pos = std::array::from_fn(|k| p.pos[k] + p.vel[k] * t);
        keep_inside(vessel, gap, p);
        left -= t;
        if left <= 0.0 {
            return;
        }
    }
}

/// Puts a particle that is too close to curved glass back, and stops it moving into the glass.
fn keep_inside(vessel: Vessel, gap: f32, p: &mut Particle) {
    // Where the glass bends sharply, one correction can fall a little short.
    for _ in 0..4 {
        let over = vessel.distance(p.pos) + gap;
        if over <= 0.0 {
            return;
        }
        let out = vessel.outward(p.pos);
        let into = dot(p.vel, out).max(0.0);
        p.pos = std::array::from_fn(|k| p.pos[k] - out[k] * over * 1.02);
        p.vel = std::array::from_fn(|k| p.vel[k] - out[k] * into);
    }
}

/// The eight grid points around a position, as offsets from the first.
#[inline(always)]
fn offsets(n: usize) -> [usize; 8] {
    let z = n * n;
    [0, 1, n, n + 1, z, z + 1, z + n, z + n + 1]
}

/// The first of those points, and each one's share.
#[inline(always)]
fn corners(at: Vec3, n: usize) -> (usize, [f32; 8]) {
    let i = at.map(|x| x as usize);
    let [x, y, z]: Vec3 = std::array::from_fn(|k| at[k] - i[k] as f32);
    let (p, q, r, s) = ((1.0 - y) * (1.0 - z), y * (1.0 - z), (1.0 - y) * z, y * z);
    let u = 1.0 - x;
    (i[0] + (i[1] + i[2] * n) * n, [u * p, x * p, u * q, x * q, u * r, x * r, u * s, x * s])
}

/// Shares a particle's mass among cells `first..first + size` on each axis of a grid of side `n`.
/// What would land in a wall is mirrored back inside.
#[inline(always)]
fn mirrored(at: Vec3, first: usize, size: usize, n: usize, mut add: impl FnMut(usize, f32)) {
    let last = first + size - 1;
    let i = at.map(|x| x as usize);
    let f: Vec3 = std::array::from_fn(|k| at[k] - i[k] as f32);
    let ends = i.map(|i| [i.clamp(first, last), (i + 1).clamp(first, last)]);
    for (z, fz) in ends[2].into_iter().zip([1.0 - f[2], f[2]]) {
        for (y, fy) in ends[1].into_iter().zip([1.0 - f[1], f[1]]) {
            for (x, fx) in ends[0].into_iter().zip([1.0 - f[0], f[0]]) {
                add(x + (y + z * n) * n, fx * fy * fz);
            }
        }
    }
}

/// The smooth field that gets drawn: mass on a finer grid, capped, then blurred.
struct Field {
    m: usize,
    slabs: Vec<Slab<f32>>,
    a: Vec<f32>,
    b: Vec<f32>,
    shown: Vec<f32>,
    glass: Option<FieldGlass>,
}

/// What the drawn field must know about curved glass.
struct FieldGlass {
    /// How full each point looks in a full vessel, before and after blurring.
    coverage: Vec<f32>,
    blurred: Vec<f32>,
    /// Points inside the glass wall, each with the point in the water that it copies.
    copies: Vec<(u32, u32)>,
}

impl Field {
    fn new(vessel: Vessel, m: usize) -> Self {
        let zero = || vec![0.0; m * m * m];
        let mut field = Self { m, slabs: Vec::new(), a: zero(), b: zero(), shown: zero(), glass: None };
        field.set_vessel(vessel);
        field
    }

    fn set_vessel(&mut self, vessel: Vessel) {
        let m = self.m;
        if vessel.shape.is_curved() {
            let coverage = coverage(vessel, m, 0);
            self.a.copy_from_slice(&coverage);
            self.blur();
            let blurred = self.a.clone();
            let h = 1.0 / m as f32;
            let copies = (0..m * m * m)
                .into_par_iter()
                .filter_map(|c| {
                    let at = [c % m, c / m % m, c / m / m].map(|i| (i as f32 + 0.5) * h - 0.5);
                    let d = vessel.distance(at);
                    if blurred[c] > 0.12 || d > 5.0 * h {
                        return None;
                    }
                    let out = vessel.outward(at);
                    let from: [usize; 3] =
                        std::array::from_fn(|k| (((at[k] - out[k] * (d + 0.3 * h) + 0.5) / h) as usize).min(m - 1));
                    Some((c as u32, (from[0] + (from[1] + from[2] * m) * m) as u32))
                })
                .collect();
            self.glass = Some(FieldGlass { coverage, blurred, copies });
        }
    }

    fn blur(&mut self) {
        let m = self.m;
        let plane = m * m;
        for _ in 0..2 {
            blur_plane(&self.a, &mut self.b, m, 1);
            blur_plane(&self.b, &mut self.a, m, m);
            let a = &self.a;
            self.b.par_chunks_mut(plane).enumerate().for_each(|(z, b)| {
                let at = |z: usize| &a[z * plane..][..plane];
                let (below, here, above) = (at(z.saturating_sub(1)), at(z), at((z + 1).min(m - 1)));
                #[allow(clippy::needless_range_loop)]
                for i in 0..plane {
                    b[i] = 0.5 * here[i] + 0.25 * (below[i] + above[i]);
                }
            });
            std::mem::swap(&mut self.a, &mut self.b);
        }
    }

    fn update(&mut self, particles: &[Particle], res: usize, inner: &[bool]) {
        let m = self.m;
        let (plane, k) = (m * m, m as f32);
        let group = particles.len().div_ceil(rayon::current_num_threads() * 2).max(2048);
        self.slabs.resize_with(particles.len().div_ceil(group), Default::default);
        self.slabs.par_iter_mut().zip(particles.par_chunks(group)).for_each(|(slab, group)| {
            let (lo, hi) = group.iter().fold((1.0f32, -1.0f32), |(l, h), p| (l.min(p.pos[2]), h.max(p.pos[2])));
            // One spare cell below zero keeps the arithmetic unsigned.
            let first = (((lo + 0.5) * k + 0.5) as usize).saturating_sub(1).min(m - 1);
            let last = (((hi + 0.5) * k + 0.5) as usize).min(m - 1);
            slab.reset(first, last + 1 - first, plane);
            for p in group {
                let at = p.pos.map(|x| (x + 0.5) * k + 0.5);
                mirrored(at, 1, m, m, |c, w| slab.cells[c - (1 + m + plane) - first * plane] += w);
            }
        });
        let (slabs, glass) = (&self.slabs, self.glass.as_ref());
        let full = 1.25 / (PER_CELL * (res as f32 / k).powi(3));
        self.a.par_chunks_mut(plane).enumerate().for_each(|(z, a)| {
            a.fill(0.0);
            for part in slabs.iter().filter_map(|s| s.plane(z, plane)) {
                a.iter_mut().zip(part).for_each(|(a, p)| *a += p);
            }
            // Bunched-up particles would leave pinholes, so cells that the solver knows to be under water
            // count as full.
            let cell = |i: usize| (2 * i + 1) * res / (2 * m) + 1;
            let n = res + 2;
            for (i, a) in a.iter_mut().enumerate() {
                let under = inner[cell(i % m) + (cell(i / m) + cell(z) * n) * n];
                let share = glass.map_or(1.0, |g| g.coverage[z * plane + i]);
                *a = if under { 1.15 * share } else { (*a * full).min(1.15 * share) };
            }
            if glass.is_some() {
                return;
            }
            // Particles never quite touch the glass: let the water next to a wall reach it.
            for y in 0..m {
                for (c, o) in [(y * m, 1), (y * m + m - 1, -1)] {
                    reach(a, c, o);
                }
            }
            for x in 0..m {
                for (c, o) in [(x, m as isize), (x + plane - m, -(m as isize))] {
                    reach(a, c, o);
                }
            }
        });
        for c in 0..if self.glass.is_some() { 0 } else { plane } {
            for (c, o) in [(c, plane as isize), (c + (m - 1) * plane, -(plane as isize))] {
                reach(&mut self.a, c, o);
            }
        }
        self.blur();
        if let Some(glass) = &self.glass {
            // Share the blurred water out over the room it has, then carry it on into the glass, so
            // that the surface meets the wall cleanly.
            let a = &mut self.a;
            a.par_iter_mut().zip(&glass.blurred).with_min_len(8192).for_each(|(a, b)| *a /= b.max(0.1));
            for &(to, from) in &glass.copies {
                a[to as usize] = a[from as usize];
            }
        }
        self.shown.par_iter_mut().zip(&self.a).with_min_len(8192).for_each(|(s, a)| *s += 0.65 * (a - *s));
    }
}

fn reach(a: &mut [f32], c: usize, step: isize) {
    let (one, two) = (c.wrapping_add_signed(step), c.wrapping_add_signed(2 * step));
    a[one] = a[one].max(a[two]);
    a[c] = a[c].max(a[one]);
}

/// A [1 2 1]/4 blur along x (`step` 1) or y (`step` m), mirrored at the ends.
fn blur_plane(from: &[f32], to: &mut [f32], m: usize, step: usize) {
    let plane = m * m;
    to.par_chunks_mut(plane).zip(from.par_chunks(plane)).for_each(|(to, from)| {
        for y in 0..m {
            for x in 0..m {
                let (c, i) = (x + y * m, if step == 1 { x } else { y });
                let low = if i == 0 { c } else { c - step };
                let high = if i == m - 1 { c } else { c + step };
                to[c] = 0.5 * from[c] + 0.25 * (from[low] + from[high]);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const WATER_FORCES: Forces = Forces { gravity: 10.0, thickness: 0.0, open: false, source: 0.0 };

    fn volume(s: &Solver) -> f32 {
        let (_, f) = s.field();
        f.iter().filter(|&&f| f > 0.5).count() as f32 / f.len() as f32
    }

    /// Distance between the highest wet and the lowest dry point of the drawn water.
    fn unevenness(s: &Solver) -> f32 {
        let (m, f) = s.field();
        let up = s.pose.turn.conj().rotate([0.0, 1.0, 0.0]);
        let (mut wet, mut dry) = (-1.0f32, 1.0f32);
        for (c, &f) in f.iter().enumerate() {
            let at = [c % m, c / m % m, c / m / m].map(|i| (i as f32 + 0.5) / m as f32 - 0.5);
            let h = dot(at, up);
            if f > 0.5 { wet = wet.max(h) } else { dry = dry.min(h) }
        }
        wet - dry
    }

    fn check(s: &Solver) {
        assert!(s.particles.iter().all(|p| p.pos.iter().all(|x| x.abs() < 0.5) && p.vel.iter().all(|v| v.is_finite())));
    }

    #[test]
    fn settles_flat_in_a_tilted_cube_and_keeps_its_volume() {
        for res in [24, 32, 40] {
            let turn = Quat::turn([0.1, 0.4, -0.3]);
            let mut s = Solver::new(Shape::Cube, res, 0.42, turn);
            for _ in 0..60 * 16 {
                s.tick(1.0 / 60.0, Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] }, WATER_FORCES);
            }
            check(&s);
            println!("res {res}: speed {:.3}, volume {:.3}, unevenness {:.3}", s.speed(), volume(&s), unevenness(&s));
            assert!((volume(&s) - 0.42).abs() < 0.02);
            assert!(s.speed() < 0.15);
            assert!(unevenness(&s) < 0.12);
        }
    }

    fn inside(s: &Solver) {
        check(s);
        let worst = s.particles.iter().map(|p| s.vessel.shape.distance(p.pos)).fold(-1.0f32, f32::max);
        assert!(worst < 0.0, "a particle is {worst} outside the glass");
    }

    /// Share of the vessel that is drawn as water.
    fn drawn_level(s: &Solver) -> f32 {
        let (m, f) = s.field();
        let room = |c: &usize| {
            s.vessel.shape.distance([c % m, c / m % m, c / m / m].map(|i| (i as f32 + 0.5) / m as f32 - 0.5)) < 0.0
        };
        let all: Vec<usize> = (0..f.len()).filter(room).collect();
        all.iter().filter(|&&c| f[c] > 0.5).count() as f32 / all.len() as f32
    }

    fn flatness(s: &Solver) -> f32 {
        let (m, f) = s.field();
        let up = s.pose.turn.conj().rotate([0.0, 1.0, 0.0]);
        let (mut wet, mut dry) = (-1.0f32, 1.0f32);
        for (c, &f) in f.iter().enumerate() {
            let at = [c % m, c / m % m, c / m / m].map(|i| (i as f32 + 0.5) / m as f32 - 0.5);
            if s.vessel.shape.distance(at) > 0.0 {
                continue;
            }
            let h = dot(at, up);
            if f > 0.5 { wet = wet.max(h) } else { dry = dry.min(h) }
        }
        wet - dry
    }

    #[test]
    fn sphere_settles_flat_and_keeps_its_volume() {
        for res in [24, 40] {
            let turn = Quat::turn([0.1, 0.4, -0.3]);
            let pose = Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] };
            let mut s = Solver::new(Shape::Sphere, res, 0.42, turn);
            for i in 0..60 * 18 {
                s.tick(1.0 / 60.0, pose, WATER_FORCES);
                if i % 180 == 0 {
                    println!("  sphere {res} {i}: speed {:.3}, level {:.3}", s.speed(), drawn_level(&s));
                }
            }
            inside(&s);
            println!(
                "sphere {res}: speed {:.3}, level {:.3}, unevenness {:.3}",
                s.speed(),
                drawn_level(&s),
                flatness(&s)
            );
            assert!((drawn_level(&s) - 0.42).abs() < 0.03);
            assert!(s.speed() < 0.2 && flatness(&s) < 0.12);
        }
    }

    #[test]
    fn hourglass_drains_through_its_neck_and_again_when_turned_over() {
        let mut turn = Quat::turn([0.0, 0.0, 0.05]);
        let mut s = Solver::new(Shape::Hourglass, 32, 0.42, turn);
        let above = |s: &Solver| {
            let up = s.pose.turn.conj().rotate([0.0, 1.0, 0.0])[1].signum();
            s.particles.iter().filter(|p| p.pos[1] * up > 0.0).count() as f32 / s.particles.len() as f32
        };
        for round in 0..2 {
            println!("round {round}: {:.3} above the neck", above(&s));
            assert!(above(&s) > 0.7);
            for i in 0..=60 * 14 {
                s.tick(1.0 / 60.0, Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] }, WATER_FORCES);
                if i % 60 == 0 {
                    println!(
                        "  {}s: {:.3} above, speed {:.2}, level {:.3}",
                        i / 60,
                        above(&s),
                        s.speed(),
                        drawn_level(&s)
                    );
                }
            }
            inside(&s);
            println!("unevenness {:.3}", flatness(&s));
            assert!(above(&s) < 0.02);
            assert!((drawn_level(&s) - 0.42).abs() < 0.04);
            for _ in 0..60 {
                turn = Quat::turn([0.0, 0.0, std::f32::consts::PI / 60.0]).mul(turn).unit();
                s.tick(1.0 / 60.0, Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] }, WATER_FORCES);
            }
        }
    }

    #[test]
    fn open_vessels_pour_out_and_a_source_keeps_them_running() {
        for shape in Shape::ALL.into_iter().filter(|s| s.mouth().is_some()) {
            let up = Quat::turn([0.0, 0.0, 0.05]).mul(shape.upright());
            let over = Quat::turn([0.0, 0.0, std::f32::consts::PI - 0.3]).mul(shape.upright());
            let still = |turn| Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] };
            let open = |source| Forces { open: true, source, ..WATER_FORCES };
            let mut s = Solver::new(shape, shape.grid(24), 0.42, up);
            let start = s.particle_count();
            let run = |s: &mut Solver, turn, forces, seconds: usize| {
                let mut spilled = 0;
                for _ in 0..60 * seconds {
                    s.tick(1.0 / 60.0, still(turn), forces);
                    spilled = spilled.max(s.spill.len());
                }
                assert!(
                    s.particles.iter().all(|p| s.vessel.distance(p.pos) < 0.001 || !shape.is_curved()),
                    "{shape:?} leaks"
                );
                spilled
            };
            // Upright and calm, nothing is lost. (An hourglass is let go in a splash.)
            for _ in 0..240 {
                s.tick(1.0 / 60.0, still(up), WATER_FORCES);
            }
            run(&mut s, up, open(0.0), 3);
            let kept = s.particle_count() as f32 / start as f32;
            let most = run(&mut s, over, open(0.0), 9);
            let left = s.particle_count() as f32 / start as f32;
            let outside = s.spill.len();
            let running = run(&mut s, over, open(0.5), 6);
            let held = s.particle_count() as f32 / start as f32;
            println!(
                "{}: kept {kept:.2} upright, {left:.2} left after pouring, {most} spilled at most, {outside} after; with source {running} spilled, {held:.2} inside",
                shape.name()
            );
            assert!(kept > 0.97, "{shape:?} spills while upright");
            assert!(left < 0.12, "{shape:?} does not empty");
            assert!(most > start / 10 && s.spilled().is_some());
            assert!(running > 200 && s.particle_count() < (s.full * 1.13) as usize);
            // Upright again, the source fills it until it runs over; closed, it returns to its level.
            run(&mut s, up, open(1.0), 9);
            assert!(!s.spill.is_empty(), "{shape:?} never runs over");
            run(&mut s, up, WATER_FORCES, 6);
            assert!((s.particle_count() as i64 - start as i64).abs() < 5 && s.spill.is_empty(), "{shape:?}");
        }
    }

    #[test]
    fn every_vessel_settles_flat_and_keeps_its_volume() {
        for shape in Shape::ALL.into_iter().skip(2) {
            let turn = Quat::turn([0.1, 0.0, -0.25]).mul(shape.upright());
            let mut s = Solver::new(shape, shape.grid(28), 0.42, turn);
            for _ in 0..60 * 15 {
                s.tick(1.0 / 60.0, Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] }, WATER_FORCES);
            }
            inside(&s);
            println!(
                "{}: speed {:.3}, level {:.3}, unevenness {:.3}",
                shape.name(),
                s.speed(),
                drawn_level(&s),
                flatness(&s)
            );
            assert!((drawn_level(&s) - 0.42).abs() < 0.04, "{shape:?}");
            assert!(s.speed() < 0.2 && flatness(&s) < 0.12, "{shape:?}");
            s.set_level(0.7);
            for _ in 0..60 * 6 {
                s.tick(1.0 / 60.0, Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] }, WATER_FORCES);
            }
            println!("  filled up to {:.3}", drawn_level(&s));
            assert!((drawn_level(&s) - 0.7).abs() < 0.05, "{shape:?}");
        }
    }

    #[test]
    fn a_spinning_donut_carries_its_water_along() {
        let mut turn = Shape::Donut.upright();
        let mut s = Solver::new(Shape::Donut, 32, 0.42, turn);
        let still = Forces { gravity: 0.0, thickness: 0.0, open: false, source: 0.0 };
        for _ in 0..60 * 5 {
            turn = turn.mul(Quat::turn([0.0, 0.06, 0.0])).unit();
            s.tick(1.0 / 60.0, Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] }, still);
        }
        // Left behind, the water would move backwards at about 1.2.
        println!("speed against the glass {:.2}", s.speed());
        assert!(s.speed() < 0.9);
    }

    #[test]
    fn curved_glass_holds_through_hard_spinning() {
        for shape in Shape::ALL.into_iter().skip(1) {
            let mut turn = Quat::IDENTITY;
            let mut s = Solver::new(shape, 32, 0.6, turn);
            for i in 0..200 {
                turn = Quat::turn([0.05, 0.02, 0.15]).mul(turn).unit();
                s.tick(
                    1.0 / 60.0,
                    Pose { turn, velocity: [(i as f32 * 0.25).sin() * 2.0, 0.0, 0.0], offset: [0.0; 3] },
                    WATER_FORCES,
                );
                inside(&s);
            }
        }
    }

    #[test]
    fn survives_hard_spinning_and_shaking() {
        let mut s = Solver::new(Shape::Cube, 32, 0.6, Quat::IDENTITY);
        let mut turn = Quat::IDENTITY;
        for i in 0..400 {
            turn = Quat::turn([0.05, 0.02, 0.15]).mul(turn).unit();
            let velocity = [(i as f32 * 0.25).sin() * 2.0, 0.0, 0.0];
            s.tick(1.0 / 60.0, Pose { turn, velocity, offset: [0.0; 3] }, WATER_FORCES);
        }
        check(&s);
        for _ in 0..600 {
            s.tick(1.0 / 60.0, Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] }, WATER_FORCES);
        }
        println!("after spinning: volume {:.3}, speed {:.3}", volume(&s), s.speed());
        assert!((volume(&s) - 0.6).abs() < 0.03);
    }

    #[test]
    fn pours_and_drains_to_the_level() {
        let pose = Pose { turn: Quat::IDENTITY, velocity: [0.0; 3], offset: [0.0; 3] };
        let mut s = Solver::new(Shape::Cube, 24, 0.2, pose.turn);
        for level in [0.8, 0.1] {
            s.set_level(level);
            for _ in 0..360 {
                s.tick(1.0 / 60.0, pose, Forces { gravity: 10.0, thickness: 0.5, open: false, source: 0.0 });
            }
            check(&s);
            println!("level {level}: volume {:.3}", volume(&s));
            assert!((volume(&s) - level).abs() < 0.03);
        }
    }
}
