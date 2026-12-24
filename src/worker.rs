//! Runs the solver on its own thread, so that the window always stays smooth.

use crate::math::Quat;
use crate::shape::Shape;
use crate::solver::{Forces, Pose, Solver};
use crate::spill::Picture;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// Grid sizes to choose from, coarsest first.
const SIZES: [usize; 8] = [24, 28, 32, 40, 48, 56, 64, 80];
/// How long a step may take when the detail is chosen automatically.
const BUDGET: Duration = Duration::from_millis(9);
/// How long trying that out may take.
const PATIENCE: Duration = Duration::from_millis(600);

pub enum Order {
    /// Start over with this many cells per side of the grid, or as many as this computer can manage.
    Restart {
        shape: Shape,
        res: Option<usize>,
        level: f32,
        turn: Quat,
    },
    Drop,
    Tick {
        dt: f32,
        pose: Pose,
        forces: Forces,
        level: f32,
        buffer: Vec<f32>,
    },
}

pub struct Frame {
    pub open: bool,
    /// Water outside the vessel.
    pub spill: Option<Picture>,
    pub shape: Shape,
    pub side: usize,
    pub field: Vec<f32>,
    pub res: usize,
    pub particles: usize,
    pub took: Duration,
}

/// Hanging up the returned sender ends the thread.
pub fn spawn() -> (Sender<Order>, Receiver<Frame>) {
    let (orders, inbox) = channel();
    let (outbox, frames) = channel();
    std::thread::Builder::new()
        .name("water".into())
        .spawn(move || run(&inbox, &outbox))
        .expect("could not start the water thread");
    (orders, frames)
}

fn run(inbox: &Receiver<Order>, outbox: &Sender<Frame>) {
    let mut solver = None;
    for order in inbox {
        match (order, &mut solver) {
            (Order::Restart { shape, res, level, turn }, _) => {
                let res = res.unwrap_or_else(|| best_size(shape, level, turn));
                solver = Some(Solver::new(shape, res, level, turn));
            }
            (Order::Drop, Some(s)) => s.drop_water(),
            (Order::Tick { dt, pose, forces, level, mut buffer }, Some(s)) => {
                let start = Instant::now();
                s.set_level(level);
                s.tick(dt, pose, forces);
                let spill = s.spilled();
                let (side, field) = s.field();
                buffer.clear();
                buffer.extend_from_slice(field);
                let frame = Frame {
                    open: s.is_open(),
                    spill,
                    shape: s.shape(),
                    side,
                    field: buffer,
                    res: s.res(),
                    particles: s.particle_count(),
                    took: start.elapsed(),
                };
                if outbox.send(frame).is_err() {
                    return;
                }
            }
            (_, None) => {}
        }
    }
}

/// Times a small simulation and works out the largest one that fits the budget.
pub fn best_size(shape: Shape, level: f32, turn: Quat) -> usize {
    let trial = 32;
    let mut s = Solver::new(shape, trial, level, turn);
    let forces = Forces { gravity: 10.0, ..Default::default() };
    let pose = Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] };
    // Slow machines show it soon; don't keep them waiting for all 24 steps.
    let begin = Instant::now();
    let mut times = Vec::new();
    while times.len() < 24 && (times.len() < 3 || begin.elapsed() < PATIENCE) {
        let start = Instant::now();
        s.tick(1.0 / 60.0, pose, forces);
        times.push(start.elapsed());
    }
    times.sort();
    let typical = times[times.len() / 2].as_secs_f32();
    let fits = |res: &&usize| typical * (**res as f32 / trial as f32).powi(3) < BUDGET.as_secs_f32();
    // Below this, the hourglass's neck would be too coarse for water to run through it well.
    let least = shape.grid(SIZES[0]);
    SIZES.iter().rev().find(fits).copied().unwrap_or(SIZES[0]).max(least)
}
