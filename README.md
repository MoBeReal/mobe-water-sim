# MoBe Water Sim

Blue water in a glass vessel that you can turn, shake and pour, for Windows and Android: a cube, sphere, egg, capsule, cylinder, cone, donut, hourglass, wine bottle or vase. The water is a real-time 3D fluid simulation.

![An open wine bottle, upside down, pouring water onto the floor](docs/screenshot.png)

## Download

**Windows:** get `MoBeWaterSim-windows-x64.exe` from the latest of the [Releases](https://github.com/MoBeReal/mobe-water-sim/releases). There's nothing to install: put it anywhere and double-click it. Windows may warn about an unknown publisher the first time, because the program isn't digitally signed: choose **More info**, then **Run anyway**. You need a graphics card with OpenGL 3.3, which almost any PC from the last ten years has.

**Android:** open the `MoBeWaterSim-android.apk` from the same page. Android asks once to allow installing apps from your browser. You need Android 8 or later and a 64-bit phone with OpenGL ES 3.0.

## Controls

| Action | Computer | Phone |
|---|---|---|
| Turn it | Drag, or arrow keys | Drag |
| Spin it | Let go while moving | Let go while moving |
| Roll it | Right-drag, or Q and E | Twist with two fingers |
| Zoom | Scroll | Pinch |
| Move a light | Drag its number; Shift moves it nearer or farther | Drag its number |
| Shake | Space | |
| Turn it over | F | |
| Take the top off, or put it back | O | |
| Full screen | F11 | |

Tilt the phone and the water stays level. **More → Follow tilt** turns that off.

- **Open top** lets water pour out, on every shape but the donut. The **Source** slider sets how strongly new water comes in.
- **Lights** opens a window for up to six lamps, each with its own colour, brightness and place.
- **Detail** sets how many particles there are. If the water moves in slow motion, choose less.

## Updates

The app looks for a newer version on GitHub when it starts and offers it. Nothing is downloaded until you choose **Update**. The switch at the bottom of the controls turns this off (on a phone, under **More**).

## Build

Install [Rust](https://rustup.rs) 1.95 or newer, then:

```
cargo run --release
```

See [DEVELOPING.md](docs/DEVELOPING.md) for Android, adding a shape, the code and releases.

## License

[MIT](LICENSE)
