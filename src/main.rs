#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window

mod app;
mod lamps;

use eframe::egui;

fn main() -> eframe::Result {
    // Leave one core for the window.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let _ = rayon::ThreadPoolBuilder::new().num_threads(cores.saturating_sub(1).max(1)).build_global();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Water Cube")
        .with_inner_size([1240.0, 860.0])
        .with_min_inner_size([420.0, 480.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Glow, ..Default::default() };
    eframe::run_native("Water Cube", options, Box::new(|cc| Ok(Box::new(app::App::new(cc)?))))
}
