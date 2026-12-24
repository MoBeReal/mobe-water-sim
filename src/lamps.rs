//! Everything for arranging the lamps: handles in the picture, and the Lights window.

use crate::lights::{HIGHEST, LOWEST, Light, MAX_LIGHTS, NEW_COLOURS, REACH, presets};
use crate::math::Vec3;
use crate::render::Camera;
use eframe::egui::{self, Align2, Color32, Pos2, Rect, RichText, Sense, Slider, Stroke, Vec2};

/// Width of the Lights window's contents.
pub const WIDTH: f32 = 262.0;

#[derive(Default)]
pub struct LightPanel {
    selected: usize,
    /// The lamp being dragged on the map.
    grabbed: Option<usize>,
    /// Arranged for a phone.
    phone: bool,
}

fn to_colour(c: Vec3) -> Color32 {
    let [r, g, b] = c.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8);
    Color32::from_rgb(r, g, b)
}

/// Black or white, whichever reads better on `c`.
fn ink_on(c: Vec3) -> Color32 {
    if 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2] > 0.5 { Color32::BLACK } else { Color32::WHITE }
}

fn dot(painter: &egui::Painter, at: Pos2, radius: f32, i: usize, light: &Light, selected: bool) {
    let fill = to_colour(light.colour).gamma_multiply(if light.on { 1.0 } else { 0.35 });
    painter.circle(at, radius, fill, Stroke::new(1.0, Color32::from_black_alpha(140)));
    if selected {
        painter.circle_stroke(at, radius + 3.0, Stroke::new(2.0, Color32::WHITE));
        painter.circle_stroke(at, radius + 4.5, Stroke::new(1.0, Color32::from_black_alpha(140)));
    }
    painter.text(
        at,
        Align2::CENTER_CENTER,
        i + 1,
        egui::FontId::proportional(radius * 1.35),
        if light.on { ink_on(light.colour) } else { Color32::WHITE },
    );
}

impl LightPanel {
    pub fn new(phone: bool) -> Self {
        Self { phone, ..Default::default() }
    }

    /// Draws a handle on every lamp in the picture. Lamps outside the picture wait at its edge.
    /// Dragging moves a lamp across the screen; with Shift, dragging up or down moves it away or nearer.
    pub fn handles(&mut self, ui: &egui::Ui, area: Rect, covered: Vec2, camera: &Camera, lights: &mut [Light]) {
        let inside = Rect::from_min_max(
            area.min + Vec2::new(22.0, 54.0),
            (area.max - (covered + Vec2::splat(22.0))).max(area.min + Vec2::new(23.0, 55.0)),
        );
        for (i, light) in lights.iter_mut().enumerate() {
            let place = |light: &Light| {
                let ([x, y], unit) = camera.project(light.position);
                (Pos2::new(area.left() + x, area.bottom() - y), unit)
            };
            let (at, unit) = place(light);
            let handle = Rect::from_center_size(inside.clamp(at), Vec2::splat(34.0));
            let response = ui
                .interact(handle, ui.scope_id().with(("lamp", i)), Sense::click_and_drag())
                .on_hover_cursor(egui::CursorIcon::Move);
            if response.is_pointer_button_down_on() {
                self.selected = i;
            }
            if response.dragged() {
                let by = response.drag_delta();
                let to = if ui.input(|i| i.modifiers.shift) {
                    camera.shift(light.position, by.x * unit, 0.0, by.y * unit * 2.0)
                } else {
                    // A lamp that waits at the edge first comes back to its handle.
                    let back = if inside.contains(at) { Vec2::ZERO } else { inside.clamp(at) - at };
                    camera.shift(light.position, (by.x + back.x) * unit, -(by.y + back.y) * unit, 0.0)
                };
                light.move_to(to);
            }
            let (at, _) = place(light);
            let shown = inside.clamp(at);
            let painter = ui.painter();
            if shown.distance(at) > 1.0 {
                // An arrowhead towards the lamp.
                let way = (at - shown).normalized();
                let side = way.rot90() * 6.0;
                let tip = [shown + way * 21.0, shown + way * 14.0 + side, shown + way * 14.0 - side];
                painter.add(egui::Shape::convex_polygon(
                    tip.to_vec(),
                    to_colour(light.colour),
                    Stroke::new(1.0, Color32::from_black_alpha(140)),
                ));
            }
            dot(painter, shown, 10.0, i, light, i == self.selected);
            response.on_hover_text("Drag to move. Hold Shift to move it nearer or farther.");
        }
    }

    pub fn window(
        &mut self,
        ctx: &egui::Context,
        covered: f32,
        open: &mut bool,
        lights: &mut Vec<Light>,
        ambient: &mut f32,
    ) {
        egui::Window::new("Lights")
            .open(open)
            .resizable(false)
            .default_size([WIDTH, 900.0])
            .anchor(Align2::RIGHT_TOP, Vec2::new(-14.0, 46.0))
            .show(ctx, |ui| {
                ui.set_width(WIDTH);
                ui.spacing_mut().slider_width = 92.0;
                egui::ScrollArea::vertical()
                    .max_height((ctx.content_rect().height() - covered - 130.0).max(120.0))
                    .show(ui, |ui| {
                        self.contents(ui, lights, ambient);
                    });
            });
    }

    fn contents(&mut self, ui: &mut egui::Ui, lights: &mut Vec<Light>, ambient: &mut f32) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = Vec2::new(6.0, 4.0);
            ui.spacing_mut().item_spacing.x = 4.0;
            for (name, room, lamps) in presets() {
                let button = if self.phone { egui::Button::new(name) } else { egui::Button::new(name).small() };
                if ui.add(button).on_hover_text("Replaces your lights with this arrangement").clicked() {
                    (*lights, *ambient, self.selected) = (lamps, room, 0);
                }
            }
        });
        ui.separator();

        let mut remove = None;
        for (i, light) in lights.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().button_padding = Vec2::new(8.0, 4.0);
                ui.checkbox(&mut light.on, "").on_hover_text("On or off");
                let mut rgb = light.colour.map(|x| (x * 255.0).round() as u8);
                if ui.color_edit_button_srgb(&mut rgb).on_hover_text("Colour").changed() {
                    light.colour = rgb.map(|x| f32::from(x) / 255.0);
                }
                if ui.selectable_label(self.selected == i, format!("Light {}", i + 1)).clicked() {
                    self.selected = i;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add(if self.phone { egui::Button::new("Remove") } else { egui::Button::new("Remove").small() })
                        .clicked()
                    {
                        remove = Some(i);
                    }
                });
            });
        }
        if let Some(i) = remove {
            lights.remove(i);
            if self.selected > i || self.selected == lights.len() {
                self.selected = self.selected.saturating_sub(1);
            }
        }
        if lights.is_empty() {
            ui.label("No lights. Only the room light is left.");
        }
        let room_left = lights.len() < MAX_LIGHTS;
        let add = ui.add_enabled(room_left, egui::Button::new("Add a light"));
        if add.on_disabled_hover_text(format!("{MAX_LIGHTS} lights is the most")).clicked() {
            lights.push(new_light(lights));
            self.selected = lights.len() - 1;
        }
        ui.separator();

        if let Some(light) = lights.get_mut(self.selected) {
            ui.label(RichText::new(format!("Light {}", self.selected + 1)).strong());
            let mut percent = light.brightness * 100.0;
            row(ui, "Brightness", self.phone, Slider::new(&mut percent, 0.0..=300.0).suffix("%").fixed_decimals(0));
            light.brightness = percent / 100.0;
            let [x, mut y, z] = light.position;
            if row(ui, "Height", self.phone, Slider::new(&mut y, LOWEST..=HIGHEST).fixed_decimals(1)) {
                light.move_to([x, y, z]);
            }
        }
        if !lights.is_empty() {
            self.map(ui, lights);
            ui.separator();
        }
        let mut percent = *ambient * 100.0;
        row(ui, "Room light", self.phone, Slider::new(&mut percent, 0.0..=150.0).suffix("%").fixed_decimals(0));
        *ambient = percent / 100.0;
    }

    /// The room from above. Drag a lamp, or click to put the selected one there.
    fn map(&mut self, ui: &mut egui::Ui, lights: &mut [Light]) {
        ui.label("Seen from above: drag to move");
        let (map, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 196.0), Sense::click_and_drag());
        let room = map.shrink(12.0);
        let size = Vec2::splat(room.size().min_elem() / (2.0 * REACH));
        let place = |p: Vec3| room.center() + Vec2::new(p[0] * size.x, p[2] * size.y);
        if let Some(mouse) = response.interact_pointer_pos() {
            if response.is_pointer_button_down_on() && self.grabbed.is_none() {
                let near = (0..lights.len())
                    .map(|i| (i, place(lights[i].position).distance(mouse)))
                    .filter(|&(_, d)| d < 16.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                self.selected = near.map_or(self.selected, |(i, _)| i);
                self.grabbed = Some(self.selected);
            }
            if let Some(light) = self.grabbed.and_then(|i| lights.get_mut(i)) {
                let at = (mouse - room.center()) / size;
                light.move_to([at.x, light.position[1], at.y]);
            }
        }
        if !response.is_pointer_button_down_on() {
            self.grabbed = None;
        }
        let painter = ui.painter_at(map);
        let visuals = ui.visuals();
        painter.rect_filled(map, 8.0, visuals.extreme_bg_color);
        let faint = visuals.weak_text_color();
        let cube = Rect::from_center_size(room.center(), size);
        painter.rect_filled(cube, 2.0, Color32::from_rgb(40, 135, 210));
        let small = egui::FontId::proportional(13.0);
        painter.text(map.center_bottom() - Vec2::new(0.0, 4.0), Align2::CENTER_BOTTOM, "You are here", small, faint);
        for (i, light) in lights.iter().enumerate() {
            dot(&painter, place(light.position), 8.0, i, light, i == self.selected);
        }
    }
}

/// A labelled slider. True when it was moved. On a phone its number can't be typed, so that no keyboard opens.
fn row(ui: &mut egui::Ui, label: &str, phone: bool, slider: Slider<'_>) -> bool {
    ui.horizontal(|ui| {
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(Vec2::new(78.0, 24.0), left, |ui| {
            ui.set_min_width(78.0);
            ui.label(label);
        });
        ui.add(slider.show_value(!phone)).changed()
    })
    .inner
}

/// A lamp in a colour and a place that no other lamp has taken.
fn new_light(lights: &[Light]) -> Light {
    let colour = NEW_COLOURS.into_iter().find(|c| lights.iter().all(|l| l.colour != *c)).unwrap_or(NEW_COLOURS[0]);
    let spots =
        [[1.5, 1.5, 0.3], [-1.5, 1.5, 0.3], [1.3, 1.3, -1.6], [-1.3, 1.3, -1.6], [0.0, 2.2, 0.6], [2.2, 1.0, 1.0]];
    let free = |s: &Vec3| lights.iter().all(|l| (0..3).map(|k| (l.position[k] - s[k]).abs()).sum::<f32>() > 0.6);
    Light::new(colour, 1.0, spots.into_iter().find(free).unwrap_or(spots[0]))
}
