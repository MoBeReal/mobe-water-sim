# MoBe Water Sim

Blue water in a glass vessel that you can turn with the mouse: a cube, sphere, egg, capsule, cylinder, cone, donut,
hourglass, wine bottle or vase. The water is a real-time 3D fluid simulation.

![An open wine bottle, upside down, pouring water onto the floor](docs/screenshot.png)

## Download

Get `MoBeWaterSim-windows-x64.exe` from the [latest release](https://github.com/MoBeReal/mobe-water-sim/releases/latest). There's
nothing to install: put it anywhere and double-click it. Windows may warn about an unknown publisher the first time, because the
program isn't digitally signed: choose **More info**, then **Run anyway**.

You need a graphics card with OpenGL 3.3, which almost any PC from the last ten years has.

On an Android phone or tablet, open `MoBeWaterSim-android.apk` from the same page. Android asks you to allow installing apps
from your browser the first time. You need Android 8 or newer and a 64-bit phone with OpenGL ES 3.0.

## Updates

The app looks for a newer version on GitHub when it starts, and offers it at the top of the picture. **Update** downloads and
checks it. On Windows the app then replaces itself and starts again; on Android the phone asks you to confirm, and the first time
also to allow MoBe Water Sim to install apps. Your settings stay. The version number is at the bottom of the controls (on a phone,
under **More**), next to a button to check now and a switch to stop checking at start-up.

## Build it yourself

```
cargo run --release
```

You need Rust 1.95 or newer. The program is written to `target\release\mobe-water-sim.exe`.

For Android you also need [Android Studio](https://developer.android.com/studio), with NDK 28.2.13676358 from its SDK Manager:

```
rustup target add aarch64-linux-android x86_64-linux-android
cd android
gradlew installRelease
```

This builds the app and puts it on the phone that is plugged in. You can also open the `android` folder in Android Studio and
press Run. `cargo run --release --example phone` tries the phone layout on a computer.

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

On a phone:

| Touch | What it does |
| --- | --- |
| Drag with one finger | Turn it; let go while moving to spin it |
| Two fingers | Pinch to zoom, twist to roll |
| Tilt the phone | The water stays level; turn this off with **More**, **Follow tilt** |
| Back | Put away what is open, then leave |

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
| `src/update.rs` | Finds newer versions on GitHub and installs them |
| `src/app.rs` | The window, mouse, keys and controls (egui) |
| `src/math.rs` | Vectors and rotations |
| `android/` | The Android app around it: `native` starts the Rust side, `MainActivity.java` reads the tilt and installs updates |
| `shaders/` | `optics.glsl` follows light through glass, air and water |

`cargo test --release` checks that the water settles flat, keeps its volume, survives hard spinning and
drains through the hourglass.
`cargo run --release --example bench` times the solver.

## Releases

GitHub builds and tests every push to `main` (see `.github/workflows/build.yml`). To publish a release, change the version in
`Cargo.toml`, run `cargo build` so that `Cargo.lock` follows, commit, and push a matching tag:

```
git tag v0.7.0
git push origin main v0.7.0
```

GitHub then publishes a release with the `.exe` and the `.apk` attached. It stops if the tag doesn't match the version.
Installed apps offer the release as soon as its files are there. Keep the names of the files, because the apps look for them.

Android only installs an update that is signed with the same key as the version before. To sign releases with your own key, make
one with `keytool -genkeypair -v -keystore key.jks -alias water -keyalg RSA -validity 10000`, keep it safe and private, and add
these secrets to the repository on GitHub: `ANDROID_KEYSTORE_BASE64` (the file, encoded with `base64 -w0 key.jks`) and
`ANDROID_KEYSTORE_PASSWORD`. Without them a release stops, and other builds get a throwaway key: such a version has to be
uninstalled before another one goes on.

## License

MIT. See [LICENSE](LICENSE).
