//! Tries the phone layout on a computer: `cargo run --release --example phone`.
//! The pretend phone rocks slowly from side to side. Add `still` to hold it upright.

use eframe::egui;
use mobe_water_sim::app::{App, Device, Phone};
use std::time::Instant;

struct Pretend {
    still: bool,
    start: Instant,
}

impl Device for Pretend {
    fn read(&self, _follows_tilt: bool) -> Phone {
        let lean = if self.still { 0.0 } else { 0.5 * self.start.elapsed().as_secs_f32().sin() };
        Phone { up: Some([lean.sin(), lean.cos()]), insets: [0.0, 32.0, 0.0, 0.0], night: false }
    }
    fn leave(&self) {}
}

fn main() -> eframe::Result {
    let phone = Pretend { still: std::env::args().any(|a| a == "still"), start: Instant::now() };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([412.0, 892.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "MoBe Water Sim phone",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc, Some(Box::new(phone)), None)?))),
    )
}
