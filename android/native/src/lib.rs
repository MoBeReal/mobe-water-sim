//! Starts MoBe Water Sim on Android. `MainActivity.java` passes on the tilt and the edges of the screen.
#![cfg(target_os = "android")]

use android_activity::AndroidApp;
use android_activity::ndk::configuration::UiModeNight;
use mobe_water_sim::app::{App, Phone};
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// The latest from `MainActivity`.
static PHONE: Mutex<Phone> = Mutex::new(Phone { up: None, insets: [0.0; 4], night: false });
static FOLLOWS_TILT: AtomicBool = AtomicBool::new(true);

fn update(change: impl FnOnce(&mut Phone)) {
    change(&mut PHONE.lock().unwrap_or_else(|e| e.into_inner()));
}

/// Which way is up, along the screen. Returns whether the water follows it.
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_mobereal_watersim_MainActivity_tilted(
    _env: *mut c_void,
    _class: *mut c_void,
    right: f32,
    up: f32,
) -> u8 {
    update(|p| p.up = Some([right, up]));
    FOLLOWS_TILT.load(Ordering::Relaxed).into()
}

/// Pixels at each side that the camera's cut-out or the system's bars take.
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_mobereal_watersim_MainActivity_inset(
    _env: *mut c_void,
    _class: *mut c_void,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
) {
    update(|p| p.insets = [left, top, right, bottom].map(|x| x as f32));
}

#[unsafe(no_mangle)]
fn android_main(android: AndroidApp) {
    // About half of a phone's cores are fast ones. Waiting for the slow ones would hold up every step.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let _ = rayon::ThreadPoolBuilder::new().num_threads((cores / 2).max(2)).build_global();

    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        persistence_path: android.internal_data_path().map(|p| p.join("app.ron")),
        android_app: Some(android.clone()),
        ..Default::default()
    };
    let read = move |follows_tilt| {
        FOLLOWS_TILT.store(follows_tilt, Ordering::Relaxed);
        let night = android.config().ui_mode_night() == UiModeNight::Yes;
        update(|p| p.night = night);
        *PHONE.lock().unwrap_or_else(|e| e.into_inner())
    };
    let run =
        eframe::run_native("MoBe Water Sim", options, Box::new(|cc| Ok(Box::new(App::new(cc, Some(Box::new(read)))?))));
    if let Err(e) = run {
        eprintln!("{e}"); // shows up in logcat
    }
}
