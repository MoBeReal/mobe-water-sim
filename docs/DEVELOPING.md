# Developing MoBe Water Sim

- `cargo test --release` checks that the water settles flat, keeps its volume, survives hard spinning and drains through the hourglass.
- `cargo run --release --example bench` times the solver.
- `cargo run --release --example phone` tries the phone layout on a computer.

## Android

You need [Android Studio](https://developer.android.com/studio), with NDK 28.2.13676358 from its SDK Manager. This builds the app and puts it on the phone that is plugged in:

```
rustup target add aarch64-linux-android x86_64-linux-android
cd android
gradlew installRelease
```

## Signing

Android only installs an update signed with the same key as the installed app. Releases are signed with the repository secrets `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD`, and the key's alias is `water`. A release stops without them, and other builds get a throwaway key. Never commit the key, and keep a backup.

## Adding a shape

Vessels are turned as if on a lathe, from discs, rings, rounded cylinders, eggs and cones that flow into each other. In
`src/shape.rs`, add a name to `Shape` and to `Shape::ALL`, describe it like `VASE`, and list it in `spec`. The shaders are
written from the same numbers, and the tests then try the new vessel too: `cargo test --release`.

## Files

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

## Releases

1. Set the version in `Cargo.toml`, run `cargo build` so that `Cargo.lock` follows, and commit.
2. Push, then push a matching tag, such as `v0.7.0`.

GitHub builds the `.exe` and the `.apk` and publishes them. It stops if the tag doesn't match the version. Keep the endings of the file names, because the updater looks for them.
