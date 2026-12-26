#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window

use eframe::egui;
use mobe_water_sim::app::App;
use mobe_water_sim::update::{System, desktop::Desktop};
use std::sync::Arc;

const NAME: &str = "MoBe Water Sim";
/// What the app was called up to version 0.5.
const OLD_NAME: &str = "Water Cube";

fn main() -> eframe::Result {
    // Leave one core for the window.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let _ = rayon::ThreadPoolBuilder::new().num_threads(cores.saturating_sub(1).max(1)).build_global();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(NAME)
        .with_inner_size([1240.0, 860.0])
        .with_min_inner_size([420.0, 480.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Glow, ..Default::default() };
    keep_settings();
    let desktop = Desktop::new().map(Arc::new);
    let system = desktop.clone().map(|d| d as Arc<dyn System>);
    let ended = eframe::run_native(NAME, options, Box::new(|cc| Ok(Box::new(App::new(cc, None, system)?))));
    if let Some(desktop) = desktop {
        desktop.restart();
    }
    ended
}

/// Settings are stored under the app's name, so the first run copies the ones from before the renaming.
fn keep_settings() {
    let (Some(old), Some(new)) = (eframe::storage_dir(OLD_NAME), eframe::storage_dir(NAME)) else { return };
    let (old, new) = (old.join("app.ron"), new.join("app.ron"));
    if old.exists() && !new.exists() {
        // Without them the app simply starts with its usual settings.
        let _ = new.parent().map(std::fs::create_dir_all);
        let _ = std::fs::copy(old, new);
    }
}
