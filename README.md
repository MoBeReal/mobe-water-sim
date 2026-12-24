# MoBe Water Sim

Blue water in a glass vessel that you can turn with the mouse: a cube, sphere, egg, capsule, cylinder, cone, donut,
hourglass, wine bottle or vase. The water is a real-time 3D fluid simulation.

![An open wine bottle, upside down, pouring water onto the floor](docs/screenshot.png)

## Download

Get the latest `MoBeWaterSim-…-windows-x64.exe` from [Releases](https://github.com/MoBeReal/mobe-water-sim/releases). There's
nothing to install: put it anywhere and double-click it. Windows may warn about an unknown publisher the first time, because the
program isn't digitally signed: choose **More info**, then **Run anyway**.

You need a graphics card with OpenGL 3.3, which almost any PC from the last ten years has.

## Build it yourself

```
cargo run --release
```

You need Rust 1.95 or newer. The program is written to `target\release\mobe-water-sim.exe`.

## Controls

| Input | What it does |
| --- | --- |
| Drag, or arrow keys | Turn it |
| Drag and let go while moving | Spin it |
| Right-drag, or Q and E | Roll it like a wheel, which suits the donut |
| Scroll | Zoom |
| Drag a numbered light | Move it; hold Shift to move it nearer or farther |
| Space | Shake |
| F | Turn over, to restart the hourglass or to pour |
| O | Take the top off, or put it back |
| F11 | Full screen |

**Detail** sets how many particles there are. "Automatic" times your computer at start-up and picks the largest size it can
run smoothly. If the simulation can't keep up, the water moves in slow motion; choose a lower detail.

## Pouring

**Open top** takes the top off every shape but the donut, so that water can pour out, splash on the floor and drain away. While
it is off, a source at the other end keeps water coming; the **Source** slider sets how strongly, and 0 turns it off. Upright, the
vessel fills until it runs over. Put the top back and the water returns to the level set by the **Water** slider.

## Lights

The **Lights** button opens a window for up to six lamps. Each has an on/off switch, a colour, a brightness and a place in the
room. Move one by dragging its numbered handle in the picture or on the map, and set its height with the slider. Lamps outside
the picture wait at its edge with an arrow. "Room light" is the light that comes from everywhere. Your arrangement is
remembered. Every lamp casts its own shadow and ripples, so many lamps need a faster graphics card.

## Adding a shape

Vessels are turned as if on a lathe, from discs, rings, rounded cylinders, eggs and cones that flow into each other. In
`src/shape.rs`, add a name to `Shape` and to `Shape::ALL`, describe it like `VASE`, and list it in `spec`. The shaders are
written from the same numbers, and the tests then try the new vessel too: `cargo test --release`.

## How it is put together

| File | Job |
| --- | --- |
| `src/solver.rs` | The water: a FLIP/PIC particle solver, multi-threaded with rayon |
| `src/spill.rs` | Water that has left the vessel: falling, splashing and draining away |
| `src/shape.rs` | The vessels, each made of a few simple parts; add more here |
| `src/worker.rs` | Runs the solver on its own thread and picks the automatic detail |
| `src/render.rs` | OpenGL drawing: light on the floor, then the ray-traced view |
| `src/lights.rs` | What a lamp is, where it may go, and the ready-made arrangements |
| `src/lamps.rs` | The Lights window and the handles in the picture |
| `src/app.rs` | The window, mouse, keys and controls (egui) |
| `src/math.rs` | Vectors and rotations |
| `shaders/` | `optics.glsl` follows light through glass, air and water |

`cargo test --release` checks that the water settles flat, keeps its volume, survives hard spinning and
drains through the hourglass.
`cargo run --release --example bench` times the solver.

## Releases

GitHub builds and tests every push to `main` (see `.github/workflows/build.yml`). To publish a release, change the version in
`Cargo.toml`, run `cargo build` so that `Cargo.lock` follows, commit, and push a matching tag:

```
git tag v0.5.2
git push origin main v0.5.2
```

GitHub then publishes a release with the `.exe` attached. It stops if the tag doesn't match the version.

## License

MIT. See [LICENSE](LICENSE).
