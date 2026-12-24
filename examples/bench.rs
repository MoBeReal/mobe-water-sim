//! `cargo run --release --example bench`: how long one step takes at each level of detail.
use mobe_water_sim::{math::Quat, shape::Shape, solver::*, worker::best_size};
use std::time::Instant;

fn main() {
    let turn = Quat::turn([0.0, 0.0, 0.2]);
    println!("{} threads", rayon::current_num_threads());
    for (shape, res) in Shape::ALL.into_iter().flat_map(|s| [32, 48, 64].map(|res| (s, res))) {
        let mut s = Solver::new(shape, res, 0.42, turn);
        let mut run = |n| {
            (0..n).for_each(|_| {
                s.tick(
                    1.0 / 60.0,
                    Pose { turn, velocity: [0.0; 3], offset: [0.0; 3] },
                    Forces { gravity: 10.0, ..Default::default() },
                )
            })
        };
        run(60);
        let start = Instant::now();
        run(60);
        let ms = start.elapsed().as_secs_f32() * 1000.0 / 60.0;
        println!("{}: {res} cells per side, {} particles: {ms:.1} ms a step", shape.name(), s.particle_count());
    }
    for shape in Shape::ALL {
        println!("Automatic detail for the {} is {}", shape.name(), best_size(shape, 0.42, turn));
    }
}
