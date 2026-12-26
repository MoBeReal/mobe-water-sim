//! The window: turning the cube, the controls, and passing work between solver and renderer.

use crate::lamps::LightPanel;
use crate::lights::Light;
use crate::math::*;
use crate::render::{Camera, LOOKS_DOWN, Renderer, Scene, held};
use crate::shape::Shape;
use crate::solver::{Forces, Pose};
use crate::update::{State, System, Updater, VERSION};
use crate::worker::{Frame, Order, spawn};
use eframe::egui::{self, Align2, Color32, Key, PointerButton, RichText, Sense, Slider, ThemePreference, Vec2};
use eframe::{egui_glow, glow};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DETAILS: [(&str, Option<usize>); 5] =
    [("Automatic", None), ("Fast", Some(28)), ("Balanced", Some(40)), ("Fine", Some(52)), ("Finest", Some(64))];

/// Width of a slider and its name on a phone: two fit next to each other.
const PHONE_CELL: f32 = 156.0;

/// What is remembered between runs.
#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(default)]
struct Settings {
    shape: Shape,
    level: f32,
    gravity: f32,
    thickness: f32,
    detail: usize,
    /// The top is off, and how strongly water flows in at the other end, in percent.
    open: bool,
    source: f32,
    lights: Vec<Light>,
    /// Light from everywhere, 1 is normal.
    ambient: f32,
    show_lights: bool,
    /// On a phone: the water stays level when the phone is tilted.
    tilt: bool,
    /// Look for a newer version at start-up.
    check_updates: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            shape: Shape::Cube,
            level: 42.0,
            gravity: 1.0,
            thickness: 0.0,
            detail: 0,
            open: false,
            source: 75.0,
            lights: vec![Light::default()],
            ambient: 1.0,
            show_lights: true,
            tilt: true,
            check_updates: true,
        }
    }
}

/// What a phone knows about itself. The app reads it before every frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Phone {
    /// Which way is up, along the screen: rightwards and upwards. Shorter than 1 when the phone leans back.
    /// None without a sensor.
    pub up: Option<[f32; 2]>,
    /// Pixels at the left, top, right and bottom that are cut out of the screen or belong to the system.
    pub insets: [f32; 4],
    /// The phone is set to dark colours.
    pub night: bool,
}

/// The way to the phone. See the `android` folder, and `examples/phone.rs` for a pretend one.
pub trait Device {
    /// Asks the phone, and tells it whether the water follows its tilt (then the screen had better not turn itself).
    fn read(&self, follows_tilt: bool) -> Phone;
    /// Puts the app in the background.
    fn leave(&self);
}

/// How far the phone is rolled to its left, in radians. None while it lies too flat to tell.
fn roll_of([right, up]: [f32; 2]) -> Option<f32> {
    (right.hypot(up) > 0.25).then(|| right.atan2(up))
}

/// A control with its name above it. On a phone all are equally wide, so that they stand in columns.
fn cell(ui: &mut egui::Ui, phone: bool, contents: impl FnOnce(&mut egui::Ui)) {
    if phone {
        let down = egui::Layout::top_down(egui::Align::Min);
        ui.allocate_ui_with_layout(Vec2::new(PHONE_CELL, 60.0), down, |ui| {
            ui.set_min_width(PHONE_CELL);
            contents(ui);
        });
    } else {
        ui.vertical(contents);
    }
}

/// How the cube moves. The mouse turns `aim`, and the cube follows it smoothly.
struct Motion {
    turn: Quat,
    aim: Quat,
    spin: Vec3,
    offset: Vec3,
    velocity: Vec3,
    shaking: Option<f32>,
    righting: bool,
    tumbling: bool,
}

impl Motion {
    fn new(shape: Shape) -> Self {
        let lean = if shape.has_two_ends() { 0.0 } else { -0.16 };
        let turn = Quat::turn([0.0, 0.0, lean]).mul(shape.upright());
        Self {
            turn,
            aim: turn,
            spin: [0.0; 3],
            offset: [0.0; 3],
            velocity: [0.0; 3],
            shaking: None,
            righting: false,
            tumbling: false,
        }
    }

    fn nudge(&mut self, by: Vec3) {
        self.righting = false;
        self.aim = Quat::turn(by).mul(self.aim).unit();
    }

    fn stand_up(&mut self, shape: Shape) {
        // An hourglass stands just as well on its other end; don't turn it over by surprise.
        let over = shape.has_two_ends() && self.aim.rotate([0.0, 1.0, 0.0])[1] < 0.0;
        self.aim =
            if over { Quat::turn([0.0, 0.0, std::f32::consts::PI]).mul(shape.upright()) } else { shape.upright() };
        (self.spin, self.tumbling, self.righting) = ([0.0; 3], false, true);
    }

    fn turn_over(&mut self) {
        self.aim = Quat::turn([0.0, 0.0, std::f32::consts::PI]).mul(self.aim).unit();
        (self.spin, self.tumbling, self.righting) = ([0.0; 3], false, true);
    }

    fn shake(&mut self) {
        self.shaking.get_or_insert(0.0);
    }

    fn advance(&mut self, dt: f32, held: bool) {
        if !held {
            if length(self.spin) > 0.02 {
                self.aim = Quat::turn(scale(self.spin, dt)).mul(self.aim).unit();
                self.spin = scale(self.spin, (-0.9 * dt).exp());
            }
            if self.tumbling {
                self.aim = Quat::turn(scale([0.35, 0.25, 0.75], dt)).mul(self.aim).unit();
            }
        }
        let rest = self.aim.mul(self.turn.conj()).to_turn();
        let angle = length(rest);
        if angle > 1e-6 {
            let (pull, limit) = if self.righting { (5.0, 3.6) } else { (16.0, 9.0) };
            let part = (angle * (1.0 - (-pull * dt).exp())).min(limit * dt);
            self.turn = Quat::turn(scale(rest, part / angle)).mul(self.turn).unit();
        }
        if angle < 0.01 {
            self.righting = false;
        }
        if let Some(t) = self.shaking {
            const LASTS: f32 = 1.5;
            let t = t + dt;
            let size = (std::f32::consts::PI * (t / LASTS).min(1.0)).sin().max(0.0);
            let to = [0.16 * (15.0 * t).sin(), 0.05 * (30.0 * t).sin(), 0.05 * (10.5 * t).sin()].map(|x| x * size);
            self.velocity = std::array::from_fn(|k| (to[k] - self.offset[k]) / dt);
            (self.offset, self.shaking) = (to, Some(t));
            if t > LASTS {
                (self.offset, self.velocity, self.shaking) = ([0.0; 3], [0.0; 3], None);
            }
        }
    }
}

/// Matches the picture's sharpness to what the graphics card can draw smoothly.
struct Sharpness {
    now: f32,
    best: f32,
    least: f32,
    frame_ms: f32,
    since: f32,
}

impl Sharpness {
    /// Phones have more pixels than power, so they start lower and may go lower.
    fn new(phone: bool) -> Self {
        let (now, best, least) = if phone { (0.5, 1.0, 0.25) } else { (1.0, 1.5, 0.4) };
        Self { now, best, least, frame_ms: 16.0, since: 0.0 }
    }

    fn update(&mut self, dt: f32) {
        self.frame_ms += 0.06 * (dt * 1000.0 - self.frame_ms);
        self.since += dt;
        if self.since > 1.2 && self.frame_ms > 24.0 && self.now > self.least {
            self.best = (self.now - 0.1).max(self.least);
            self.now = (self.now * if self.frame_ms > 40.0 { 0.7 } else { 0.85 }).max(self.least);
            (self.since, self.frame_ms) = (0.0, 17.0);
        } else if self.since > 3.0 && self.frame_ms < 18.0 && self.now < self.best - 0.05 {
            self.now = (self.now + 0.15).min(self.best);
            self.since = 0.0;
        }
    }
}

pub struct App {
    settings: Settings,
    motion: Motion,
    sharpness: Sharpness,
    distance: f32,
    orders: Sender<Order>,
    frames: Receiver<Frame>,
    /// True while the solver has a step to do.
    waiting: bool,
    buffer: Vec<f32>,
    owed: f32,
    last: Instant,
    status: Option<(usize, usize, Duration)>,
    /// The shape in the picture: the old one until the new one's first water arrives.
    shown: Shape,
    shown_open: bool,
    /// How far the camera has stepped back for an open vessel, 0 to 1.
    back_off: f32,
    covered: f32,
    lamps: LightPanel,
    renderer: Arc<Mutex<Renderer>>,
    /// Set on a phone, where the controls are arranged for fingers.
    phone: Option<Box<dyn Device>>,
    /// On a phone: all the controls are out, not just the first row.
    more: bool,
    /// How far the camera and the vessel are rolled, following the phone.
    roll: f32,
    /// Two fingers have been on the picture since it was last touched.
    pinched: bool,
    updater: Option<Updater>,
    /// The version that the user doesn't want to hear about until the next start.
    put_off: Option<String>,
}

impl App {
    /// Pass `phone` to arrange everything for a phone, and `system` if the app can update itself.
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        phone: Option<Box<dyn Device>>,
        system: Option<Arc<dyn System>>,
    ) -> Result<Self, String> {
        let gl = cc.gl.as_ref().ok_or("MoBe Water Sim needs OpenGL 3.3 or OpenGL ES 3.0, or newer.")?;
        let stored = cc.storage.and_then(|s| eframe::get_value(s, eframe::APP_KEY));
        // On a phone, the Lights window would hide the cube, so it waits to be asked for.
        let settings: Settings =
            stored.unwrap_or_else(|| Settings { show_lights: phone.is_none(), ..Default::default() });
        let renderer = Renderer::new(gl, settings.shape)?;
        let settings_shape = settings.shape;
        let motion = Motion::new(settings.shape);
        cc.egui_ctx.all_styles_mut(|style| {
            style.spacing.slider_width = 130.0;
            style.spacing.button_padding = Vec2::new(12.0, 7.0);
            style.spacing.item_spacing = Vec2::new(10.0, 8.0);
            for font in style.text_styles.values_mut() {
                font.size *= 1.12;
            }
            style.visuals.slider_trailing_fill = true;
            if phone.is_some() {
                style.spacing.interact_size.y = 34.0;
                (style.spacing.icon_width, style.spacing.icon_width_inner) = (24.0, 14.0);
                style.spacing.slider_width = 150.0;
                style.spacing.item_spacing = Vec2::splat(8.0);
            }
            let dark = style.visuals.dark_mode;
            let pick = |night: [u8; 3], day: [u8; 3]| {
                let [r, g, b] = if dark { night } else { day };
                Color32::from_rgb(r, g, b)
            };
            style.visuals.window_fill = pick([21, 33, 43], [255, 255, 255]);
            style.visuals.window_stroke.color = pick([44, 62, 77], [214, 217, 220]);
            style.visuals.selection.bg_fill = pick([24, 104, 168], [152, 205, 243]);
            for w in [
                &mut style.visuals.widgets.inactive,
                &mut style.visuals.widgets.hovered,
                &mut style.visuals.widgets.active,
                &mut style.visuals.widgets.open,
            ] {
                w.corner_radius = 8.into();
            }
        });
        let (orders, frames) = spawn();
        let app = Self {
            settings,
            motion,
            sharpness: Sharpness::new(phone.is_some()),
            distance: 3.15,
            orders,
            frames,
            waiting: false,
            buffer: Vec::new(),
            owed: 0.0,
            last: Instant::now(),
            status: None,
            shown: settings_shape,
            shown_open: false,
            back_off: 0.0,
            covered: 0.0,
            lamps: LightPanel::new(phone.is_some()),
            renderer: Arc::new(Mutex::new(renderer)),
            phone,
            more: false,
            roll: 0.0,
            pinched: false,
            updater: system.map(Updater::new),
            put_off: None,
        };
        app.restart();
        Ok(app)
    }

    fn restart(&self) {
        let shape = self.settings.shape;
        let res = DETAILS.get(self.settings.detail).and_then(|d| d.1).map(|res| shape.grid(res));
        let _ =
            self.orders.send(Order::Restart { shape, res, level: self.settings.level / 100.0, turn: self.pose().turn });
    }

    /// Where the vessel is in the room: `motion` is seen from the camera, which rolls with the phone.
    fn pose(&self) -> Pose {
        let held = held(self.roll);
        Pose {
            turn: held.mul(self.motion.turn).unit(),
            velocity: held.rotate(self.motion.velocity),
            offset: held.rotate(self.motion.offset),
        }
    }

    /// Rolls the camera and the vessel along with the phone, so that down stays down.
    fn follow_phone(&mut self, phone: Phone, dt: f32) {
        use std::f32::consts::{PI, TAU};
        let to = match phone.up {
            Some(up) if self.settings.tilt => roll_of(up).unwrap_or(self.roll),
            _ => 0.0,
        };
        let short_way = (to - self.roll + PI).rem_euclid(TAU) - PI;
        self.roll += (short_way * (1.0 - (-14.0 * dt).exp())).clamp(-9.0 * dt, 9.0 * dt);
    }

    /// Collects a finished step and asks for the next one.
    fn exchange(&mut self, gl: &glow::Context, dt: f32) {
        // If the solver can't keep up, the water slows down rather than jumping.
        self.owed = (self.owed + dt).min(1.0 / 30.0);
        if let Ok(frame) = self.frames.try_recv() {
            if let Ok(mut r) = self.renderer.lock() {
                r.set_water(gl, frame.side, &frame.field);
                r.set_spill(gl, frame.spill.as_ref());
            }
            (self.shown, self.shown_open) = (frame.shape, frame.open);
            if self.phone.is_some() && self.status.is_none() {
                // Shows up in logcat, since a phone's screen has no room for it.
                eprintln!("first water: detail {}, {:.0} ms a step", frame.res, frame.took.as_secs_f32() * 1e3);
            }
            self.status = Some((frame.res, frame.particles, frame.took));
            self.buffer = frame.field;
            self.waiting = false;
        }
        if !self.waiting && self.owed > 1.0 / 80.0 {
            let order = Order::Tick {
                dt: self.owed,
                pose: self.pose(),
                forces: Forces {
                    gravity: self.settings.gravity * 10.0,
                    thickness: self.settings.thickness / 100.0,
                    open: self.settings.open,
                    source: self.settings.source / 100.0,
                },
                level: self.settings.level / 100.0,
                buffer: std::mem::take(&mut self.buffer),
            };
            self.waiting = self.orders.send(order).is_ok();
            self.owed = 0.0;
        }
    }

    fn mouse_and_keys(&mut self, ui: &egui::Ui, view: &egui::Response) {
        let ctx = ui.ctx();
        let per_point = 3.4 / view.rect.size().min_elem();
        // The left button turns; the right button rolls, like a wheel seen from the front.
        let rolling = view.dragged_by(PointerButton::Secondary) || view.drag_stopped_by(PointerButton::Secondary);
        let as_turn = |v: Vec2| {
            if rolling { [0.0, 0.0, -v.x * per_point] } else { [v.y * per_point, v.x * per_point, 0.0] }
        };
        let down = view.is_pointer_button_down_on();
        if down {
            self.motion.spin = [0.0; 3];
        }
        // Two fingers roll and zoom. The finger that stays down last neither turns nor spins.
        let fingers = ctx.multi_touch().filter(|_| down);
        self.pinched = fingers.is_some() || self.pinched && (down || view.drag_stopped());
        if let Some(fingers) = fingers {
            self.motion.nudge(scale([0.0, LOOKS_DOWN.sin(), LOOKS_DOWN.cos()], -fingers.rotation_delta));
        } else if view.dragged() && !self.pinched {
            self.motion.nudge(as_turn(view.drag_delta()));
        }
        if view.drag_stopped() && !self.pinched {
            let flick = as_turn(ctx.input(|i| i.pointer.velocity()));
            let speed = length(flick);
            if speed > 0.6 {
                self.motion.spin = scale(flick, (7.0 / speed).min(1.0));
            }
        }
        if view.hovered() || fingers.is_some() {
            let (scroll, pinch) = ctx.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            self.distance = (self.distance * (-scroll * 0.002).exp() / pinch).clamp(2.3, 9.0);
        }
        if let Some(phone) = self.phone.as_ref().filter(|_| ctx.input(|i| i.key_pressed(Key::BrowserBack))) {
            // Back puts away what is open, and leaves when nothing is.
            if self.settings.show_lights || self.more {
                (self.settings.show_lights, self.more) = (false, false);
            } else {
                phone.leave();
            }
        }
        if ctx.input(|i| i.key_pressed(Key::F11)) {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }
        // The rest only when no slider or button is taking the keys.
        if ctx.memory(|m| m.focused().is_some()) {
            return;
        }
        let dt = ctx.input(|i| i.stable_dt).min(0.05);
        let down = |k| ctx.input(|i| i.key_down(k));
        for (key, by) in [
            (Key::ArrowLeft, [0.0, -2.2, 0.0]),
            (Key::ArrowRight, [0.0, 2.2, 0.0]),
            (Key::ArrowUp, [-2.2, 0.0, 0.0]),
            (Key::ArrowDown, [2.2, 0.0, 0.0]),
            (Key::Q, [0.0, 0.0, 2.2]),
            (Key::E, [0.0, 0.0, -2.2]),
        ] {
            if down(key) {
                self.motion.nudge(scale(by, dt));
            }
        }
        if ctx.input(|i| i.key_pressed(Key::O)) {
            self.settings.open ^= true;
        }
        if ctx.input(|i| i.key_pressed(Key::F)) {
            self.motion.turn_over();
        }
        if ctx.input(|i| i.key_pressed(Key::Space)) {
            self.motion.shake();
        }
    }

    fn shape_picker(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.settings;
        egui::ComboBox::from_id_salt("shape").width(112.0).height(480.0).selected_text(s.shape.name()).show_ui(
            ui,
            |ui| {
                for shape in Shape::ALL {
                    ui.selectable_value(&mut s.shape, shape, shape.name());
                }
            },
        );
    }

    fn shake_button(&mut self, ui: &mut egui::Ui) {
        if ui.button("Shake").clicked() {
            self.motion.shake();
        }
    }

    fn turn_over_button(&mut self, ui: &mut egui::Ui) {
        if ui.button("Turn over").on_hover_text("Or press F").clicked() {
            self.motion.turn_over();
        }
    }

    fn open_button(&mut self, ui: &mut egui::Ui) {
        let can_open = self.settings.shape.mouth().is_some();
        let open = egui::Button::new("Open top").selected(self.settings.open && can_open);
        let open = ui.add_enabled(can_open, open).on_disabled_hover_text("A donut has no end to open");
        if open.on_hover_text("Lets the water pour out, and starts a source at the other end. Or press O.").clicked() {
            self.settings.open ^= true;
        }
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let before = (self.settings.shape, self.settings.detail);
        let phone = self.phone.is_some();
        if phone {
            ui.horizontal_wrapped(|ui| {
                self.shape_picker(ui);
                self.shake_button(ui);
                self.turn_over_button(ui);
                self.open_button(ui);
                // There is room for one of these at a time.
                let s = &mut self.settings;
                if ui.add(egui::Button::new("Lights").selected(s.show_lights)).clicked() {
                    (s.show_lights, self.more) = (!s.show_lights, false);
                }
                if ui.add(egui::Button::new("More").selected(self.more)).clicked() {
                    (self.more, s.show_lights) = (!self.more, false);
                }
            });
        }
        if !phone || self.more {
            self.sliders(ui, phone);
        }
        if (self.settings.shape, self.settings.detail) != before {
            if self.settings.shape != before.0 {
                self.motion = Motion::new(self.settings.shape);
            }
            self.restart();
        }
        if !phone || self.more {
            self.buttons(ui, phone);
        }
    }

    fn sliders(&mut self, ui: &mut egui::Ui, phone: bool) {
        ui.horizontal_wrapped(|ui| {
            if !phone {
                ui.vertical(|ui| {
                    ui.label(RichText::new("Shape").strong());
                    self.shape_picker(ui);
                });
            }
            let s = &mut self.settings;
            let liquid = match s.thickness {
                t if t < 8.0 => "Water",
                t if t < 35.0 => "Oil",
                t if t < 70.0 => "Syrup",
                _ => "Honey",
            };
            // On a phone the value goes next to the name, where a tap doesn't open the keyboard.
            let mut slider = |label: &str, value: String, slider: Slider<'_>| {
                cell(ui, phone, |ui| {
                    if phone {
                        ui.label(RichText::new(format!("{label}: {value}")).strong());
                        ui.add(slider.show_value(false).text(""));
                    } else {
                        ui.label(RichText::new(label).strong());
                        ui.add(slider);
                    }
                });
            };
            let (level, gravity, source) =
                (format!("{:.0}%", s.level), format!("{:.2} g", s.gravity), format!("{:.0}%", s.source));
            slider("Water", level, Slider::new(&mut s.level, 10.0..=85.0).suffix("%").fixed_decimals(0));
            slider("Gravity", gravity, Slider::new(&mut s.gravity, 0.0..=2.0).suffix(" g").fixed_decimals(2));
            let thickness = Slider::new(&mut s.thickness, 0.0..=100.0).show_value(false).text(liquid);
            slider("Thickness", liquid.into(), thickness);
            if s.open && s.shape.mouth().is_some() {
                slider("Source", source, Slider::new(&mut s.source, 0.0..=100.0).suffix("%").fixed_decimals(0));
            }
            cell(ui, phone, |ui| {
                ui.label(RichText::new("Detail").strong());
                s.detail = s.detail.min(DETAILS.len() - 1);
                egui::ComboBox::from_id_salt("detail").selected_text(DETAILS[s.detail].0).show_ui(ui, |ui| {
                    for (i, (name, _)) in DETAILS.iter().enumerate() {
                        ui.selectable_value(&mut s.detail, i, *name);
                    }
                });
            });
        });
    }

    fn buttons(&mut self, ui: &mut egui::Ui, phone: bool) {
        ui.horizontal_wrapped(|ui| {
            if !phone {
                self.shake_button(ui);
            }
            if ui.button("Drop the water").clicked() {
                let _ = self.orders.send(Order::Drop);
            }
            if ui.add(egui::Button::new("Tumble").selected(self.motion.tumbling)).clicked() {
                self.motion.tumbling ^= true;
                self.motion.righting = false;
            }
            if ui.button("Turn upright").clicked() {
                self.motion.stand_up(self.settings.shape);
            }
            if phone {
                ui.toggle_value(&mut self.settings.tilt, "Follow tilt");
            } else {
                self.turn_over_button(ui);
                self.open_button(ui);
                ui.toggle_value(&mut self.settings.show_lights, "Lights");
                ui.separator();
            }
            let mut theme = ui.ctx().options(|o| o.theme_preference);
            for (name, choice) in [
                ("Bright room", ThemePreference::Light),
                ("Dark room", ThemePreference::Dark),
                (if phone { "Match phone" } else { "Match Windows" }, ThemePreference::System),
            ] {
                ui.selectable_value(&mut theme, choice, name);
            }
            ui.ctx().set_theme(theme);
        });
        self.version(ui);
    }

    /// Which version this is, and whether there is a newer one.
    fn version(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.set_row_height(ui.text_style_height(&egui::TextStyle::Button) + 2.0 * ui.spacing().button_padding.y);
            ui.label(format!("Version {VERSION}"));
            let Some(updater) = &mut self.updater else { return };
            let state = updater.state();
            let busy = matches!(state, State::Checking | State::Downloading(_) | State::Restart);
            if ui.add_enabled(!busy, egui::Button::new("Check for updates")).clicked() {
                self.put_off = None;
                updater.check(true);
            }
            ui.checkbox(&mut self.settings.check_updates, "Check at start-up");
            match state {
                State::Checking => ui.label("Checking…"),
                State::UpToDate => ui.label("This is the newest version."),
                State::CheckFailed(why) => ui.label(why),
                State::Available(new) => ui.label(format!("Version {} is available.", new.version)),
                _ => return,
            };
        });
    }

    /// Offers a newer version at the top of the picture.
    fn offer_update(&mut self, ctx: &egui::Context, safe: egui::Rect) {
        let Some(updater) = &mut self.updater else { return };
        if self.settings.check_updates {
            updater.check_daily();
        }
        let state = updater.state();
        let new = match &state {
            State::Restart => return ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            State::Available(new) | State::UpdateFailed(new, _) if self.put_off.as_ref() != Some(&new.version) => new,
            State::Downloading(new) => new,
            _ => return,
        };
        egui::Area::new(egui::Id::unique("update"))
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, 44.0))
            .constrain(true)
            .show(ctx, |ui| {
                ui.set_max_width((safe.width() - 44.0).min(460.0));
                egui::Frame::window(ui.style()).inner_margin(14).corner_radius(14).show(ui, |ui| {
                    if let State::Downloading(_) = state {
                        ui.label(RichText::new(format!("Getting version {}", new.version)).strong());
                        ui.add(egui::ProgressBar::new(updater.progress(new)).show_percentage());
                        return;
                    }
                    let mut again = "Update";
                    if let State::UpdateFailed(_, why) = &state {
                        ui.label(RichText::new(format!("Version {} couldn't be installed", new.version)).strong());
                        ui.label(why);
                        again = "Try again";
                    } else {
                        ui.label(RichText::new(format!("Version {} is available", new.version)).strong());
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(again).clicked() {
                            updater.update();
                        }
                        if ui.button("Later").clicked() {
                            self.put_off = Some(new.version.clone());
                        }
                        ui.hyperlink_to("See it on GitHub", &new.page);
                    });
                });
            });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let dt = self.last.elapsed().as_secs_f32();
        self.last = Instant::now();
        if dt > 0.0 && dt < 0.5 {
            self.sharpness.update(dt);
        }

        let area = ui.max_rect();
        let safe = ui.ctx().content_rect(); // without what is cut out of a phone's screen
        let view = ui.interact(area, ui.scope_id().with("cube"), Sense::click_and_drag());
        if view.drag_started() || view.clicked() {
            ui.ctx().memory_mut(|m| m.stop_text_input()); // give the keys back to the cube
        }
        self.mouse_and_keys(ui, &view);
        let view = view.on_hover_and_drag_cursor(egui::CursorIcon::Grab);
        let dt = dt.clamp(0.001, 0.05);
        self.motion.advance(dt, view.is_pointer_button_down_on());
        if let Some(phone) = self.phone.as_ref().map(|p| p.read(self.settings.tilt)) {
            self.follow_phone(phone, dt);
        }
        if let Some(gl) = frame.gl() {
            self.exchange(gl, dt);
        }

        let night = ui.visuals().dark_mode;
        let scene_covered = self.covered / area.height().max(1.0);
        // Make room for the Lights window, unless that would leave too little for the cube.
        let beside = if self.settings.show_lights { crate::lamps::WIDTH + 40.0 } else { 0.0 };
        let aside = if area.width() > beside + 420.0 { beside / area.width() } else { 0.0 };
        // With the top off, step back to show where the water lands.
        self.back_off += (f32::from(u8::from(self.shown_open)) - self.back_off) * (1.0 - (-3.0 * dt).exp());
        let distance = self.distance * self.shown.closeness() * (1.0 + 0.32 * self.back_off);
        let pose = self.pose();
        let scene = Scene {
            shape: self.shown,
            open: self.shown_open,
            turn: pose.turn,
            offset: pose.offset,
            roll: self.roll,
            night,
            distance,
            covered: scene_covered,
            aside,
            sharpness: self.sharpness.now,
            lights: self.settings.lights.clone(),
            ambient: self.settings.ambient,
        };
        let renderer = self.renderer.clone();
        ui.painter().add(egui::PaintCallback {
            rect: area,
            callback: Arc::new(egui_glow::CallbackFn::new(move |info, painter| {
                let v = info.viewport_in_pixels();
                let area = [v.left_px, v.from_bottom_px, v.width_px, v.height_px];
                if let Ok(mut r) = renderer.lock() {
                    r.paint(painter.gl(), &scene, painter.intermediate_fbo(), area);
                }
            })),
        });

        if self.settings.show_lights {
            let camera = Camera::new(area.width(), area.height(), scene_covered, aside, distance, self.roll);
            let covered = Vec2::new(aside * area.width(), self.covered);
            self.lamps.handles(ui, area, covered, &camera, &mut self.settings.lights);
        }

        let ink = if night || self.settings.ambient < 0.5 {
            Color32::from_rgb(163, 182, 196)
        } else {
            Color32::from_rgb(70, 88, 106)
        };
        let note = |at: Align2, text: String| {
            let inset = Vec2::new(if at == Align2::LEFT_TOP { 16.0 } else { -16.0 }, 14.0);
            let font = egui::TextStyle::Body.resolve(ui.style());
            ui.painter().text(at.pos_in_rect(&safe) + inset, at, text, font, ink);
        };
        note(
            Align2::LEFT_TOP,
            if self.phone.is_some() {
                "Drag to turn, flick to spin, two fingers to zoom and roll".into()
            } else {
                "Drag to turn, right-drag to roll, flick to spin, scroll to zoom, Space to shake".into()
            },
        );
        if area.width() > 860.0 {
            note(
                Align2::RIGHT_TOP,
                match self.status {
                    Some((res, n, took)) => {
                        format!(
                            "{} thousand particles, detail {res}, {:.0} ms a step",
                            n / 1000,
                            took.as_secs_f32() * 1e3
                        )
                    }
                    None => "Filling the cube".into(),
                },
            );
        }

        let panel = egui::Area::new(egui::Id::unique("controls"))
            .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -14.0))
            .constrain(true)
            .show(ui.ctx(), |ui| {
                ui.set_max_width((safe.width() - if self.phone.is_some() { 44.0 } else { 60.0 }).min(1100.0));
                egui::Frame::window(ui.style()).inner_margin(14).corner_radius(14).show(ui, |ui| self.controls(ui));
            });
        if self.settings.show_lights {
            let Settings { lights, ambient, show_lights, .. } = &mut self.settings;
            self.lamps.window(ui.ctx(), self.covered, show_lights, lights, ambient);
        }
        self.offer_update(ui.ctx(), safe);
        self.covered = panel.response.rect.height() + 14.0 + (area.bottom() - safe.bottom());
        ui.ctx().request_repaint();
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let Some(phone) = self.phone.as_ref().map(|p| p.read(self.settings.tilt)) else { return };
        let [left, top, right, bottom] = phone.insets.map(|x| x / ctx.pixels_per_point());
        input.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { left, right, top, bottom }));
        ctx.options_mut(|o| o.fallback_theme = if phone.night { egui::Theme::Dark } else { egui::Theme::Light });
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.settings);
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        if let (Some(gl), Ok(r)) = (gl, self.renderer.lock()) {
            r.destroy(gl);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rolled_phone_keeps_up_pointing_up() {
        for roll in [0.0f32, 0.5, -1.2, 3.0] {
            // Tipped to its left by `roll`, the phone finds up to the right of its own top edge.
            let up = [roll.sin(), roll.cos()];
            let found = roll_of(up).unwrap();
            assert!((found - roll).abs() < 1e-4);
            // In the picture, the way up from the middle of the room has to run the same way.
            let camera = Camera::new(400.0, 400.0, 0.0, 0.0, 3.0, found);
            let ([x0, y0], _) = camera.project([0.0; 3]);
            let ([x, y], _) = camera.project([0.0, 0.1, 0.0]);
            let long = (x - x0).hypot(y - y0);
            assert!(((x - x0) / long - up[0]).abs() < 1e-3 && ((y - y0) / long - up[1]).abs() < 1e-3);
        }
        assert_eq!(roll_of([0.05, 0.1]), None);
    }
}
