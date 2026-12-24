//! The window: turning the cube, the controls, and passing work between solver and renderer.

use crate::lamps::LightPanel;
use eframe::egui::{self, Align2, Color32, Key, PointerButton, RichText, Sense, Slider, ThemePreference, Vec2};
use eframe::{egui_glow, glow};
use mobe_water_sim::lights::Light;
use mobe_water_sim::math::*;
use mobe_water_sim::render::{Camera, Renderer, Scene};
use mobe_water_sim::shape::Shape;
use mobe_water_sim::solver::{Forces, Pose};
use mobe_water_sim::worker::{Frame, Order, spawn};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const DETAILS: [(&str, Option<usize>); 5] =
    [("Automatic", None), ("Fast", Some(28)), ("Balanced", Some(40)), ("Fine", Some(52)), ("Finest", Some(64))];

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
        }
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
    frame_ms: f32,
    since: f32,
}

impl Sharpness {
    fn update(&mut self, dt: f32) {
        self.frame_ms += 0.06 * (dt * 1000.0 - self.frame_ms);
        self.since += dt;
        if self.since > 1.2 && self.frame_ms > 24.0 && self.now > 0.4 {
            self.best = (self.now - 0.1).max(0.4);
            self.now = (self.now * if self.frame_ms > 40.0 { 0.7 } else { 0.85 }).max(0.4);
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
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        let gl = cc.gl.as_ref().ok_or("MoBe Water Sim needs OpenGL 3.3 or newer.")?;
        let settings: Settings = cc.storage.and_then(|s| eframe::get_value(s, eframe::APP_KEY)).unwrap_or_default();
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
            sharpness: Sharpness { now: 1.0, best: 1.5, frame_ms: 16.0, since: 0.0 },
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
            lamps: LightPanel::default(),
            renderer: Arc::new(Mutex::new(renderer)),
        };
        app.restart();
        Ok(app)
    }

    fn restart(&self) {
        let shape = self.settings.shape;
        let res = DETAILS.get(self.settings.detail).and_then(|d| d.1).map(|res| shape.grid(res));
        let _ =
            self.orders.send(Order::Restart { shape, res, level: self.settings.level / 100.0, turn: self.motion.turn });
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
            self.status = Some((frame.res, frame.particles, frame.took));
            self.buffer = frame.field;
            self.waiting = false;
        }
        if !self.waiting && self.owed > 1.0 / 80.0 {
            let order = Order::Tick {
                dt: self.owed,
                pose: Pose { turn: self.motion.turn, velocity: self.motion.velocity, offset: self.motion.offset },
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
        if view.is_pointer_button_down_on() {
            self.motion.spin = [0.0; 3];
        }
        if view.dragged() {
            self.motion.nudge(as_turn(view.drag_delta()));
        }
        if view.drag_stopped() {
            let flick = as_turn(ctx.input(|i| i.pointer.velocity()));
            let speed = length(flick);
            if speed > 0.6 {
                self.motion.spin = scale(flick, (7.0 / speed).min(1.0));
            }
        }
        if view.hovered() {
            let (scroll, pinch) = ctx.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
            self.distance = (self.distance * (-scroll * 0.002).exp() / pinch).clamp(2.3, 9.0);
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

    fn controls(&mut self, ui: &mut egui::Ui) {
        let before = (self.settings.shape, self.settings.detail);
        ui.horizontal_wrapped(|ui| {
            let s = &mut self.settings;
            let liquid = match s.thickness {
                t if t < 8.0 => "Water",
                t if t < 35.0 => "Oil",
                t if t < 70.0 => "Syrup",
                _ => "Honey",
            };
            ui.vertical(|ui| {
                ui.label(RichText::new("Shape").strong());
                egui::ComboBox::from_id_salt("shape").width(112.0).height(480.0).selected_text(s.shape.name()).show_ui(
                    ui,
                    |ui| {
                        for shape in Shape::ALL {
                            ui.selectable_value(&mut s.shape, shape, shape.name());
                        }
                    },
                );
            });
            let mut slider = |label: &str, slider: Slider<'_>| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(label).strong());
                    ui.add(slider);
                });
            };
            slider("Water", Slider::new(&mut s.level, 10.0..=85.0).suffix("%").fixed_decimals(0));
            slider("Gravity", Slider::new(&mut s.gravity, 0.0..=2.0).suffix(" g").fixed_decimals(2));
            slider("Thickness", Slider::new(&mut s.thickness, 0.0..=100.0).show_value(false).text(liquid));
            if s.open && s.shape.mouth().is_some() {
                slider("Source", Slider::new(&mut s.source, 0.0..=100.0).suffix("%").fixed_decimals(0));
            }
            ui.vertical(|ui| {
                ui.label(RichText::new("Detail").strong());
                s.detail = s.detail.min(DETAILS.len() - 1);
                egui::ComboBox::from_id_salt("detail").selected_text(DETAILS[s.detail].0).show_ui(ui, |ui| {
                    for (i, (name, _)) in DETAILS.iter().enumerate() {
                        ui.selectable_value(&mut s.detail, i, *name);
                    }
                });
            });
        });
        if (self.settings.shape, self.settings.detail) != before {
            if self.settings.shape != before.0 {
                self.motion = Motion::new(self.settings.shape);
            }
            self.restart();
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Shake").clicked() {
                self.motion.shake();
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
            if ui.button("Turn over").on_hover_text("Or press F").clicked() {
                self.motion.turn_over();
            }
            let can_open = self.settings.shape.mouth().is_some();
            let open = egui::Button::new("Open top").selected(self.settings.open && can_open);
            let open = ui.add_enabled(can_open, open).on_disabled_hover_text("A donut has no end to open");
            if open
                .on_hover_text("Lets the water pour out, and starts a source at the other end. Or press O.")
                .clicked()
            {
                self.settings.open ^= true;
            }
            ui.toggle_value(&mut self.settings.show_lights, "Lights");
            ui.separator();
            let mut theme = ui.ctx().options(|o| o.theme_preference);
            for (name, choice) in [
                ("Bright room", ThemePreference::Light),
                ("Dark room", ThemePreference::Dark),
                ("Match Windows", ThemePreference::System),
            ] {
                ui.selectable_value(&mut theme, choice, name);
            }
            ui.ctx().set_theme(theme);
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
        let view = ui.interact(area, ui.scope_id().with("cube"), Sense::click_and_drag());
        if view.drag_started() || view.clicked() {
            ui.ctx().memory_mut(|m| m.stop_text_input()); // give the keys back to the cube
        }
        self.mouse_and_keys(ui, &view);
        let view = view.on_hover_and_drag_cursor(egui::CursorIcon::Grab);
        let dt = dt.clamp(0.001, 0.05);
        self.motion.advance(dt, view.is_pointer_button_down_on());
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
        let scene = Scene {
            shape: self.shown,
            open: self.shown_open,
            turn: self.motion.turn,
            offset: self.motion.offset,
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
            let camera = Camera::new(area.width(), area.height(), scene_covered, aside, distance);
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
            ui.painter().text(at.pos_in_rect(&area) + inset, at, text, font, ink);
        };
        note(
            Align2::LEFT_TOP,
            "Drag to turn, right-drag to roll, flick to spin, scroll to zoom, Space to shake".into(),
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
                ui.set_max_width((area.width() - 60.0).min(1100.0));
                egui::Frame::window(ui.style()).inner_margin(14).corner_radius(14).show(ui, |ui| self.controls(ui));
            });
        if self.settings.show_lights {
            let Settings { lights, ambient, show_lights, .. } = &mut self.settings;
            self.lamps.window(ui.ctx(), self.covered, show_lights, lights, ambient);
        }
        self.covered = panel.response.rect.height() + 14.0;
        ui.ctx().request_repaint();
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
