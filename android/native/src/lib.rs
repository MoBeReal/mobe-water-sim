//! Starts MoBe Water Sim on Android. `MainActivity.java` passes on the tilt and the edges of the screen.
#![cfg(target_os = "android")]

use android_activity::AndroidApp;
use android_activity::ndk::configuration::UiModeNight;
use jni::objects::JObject;
use jni::{JavaVM, jni_sig, jni_str};
use mobe_water_sim::app::{App, Device, Phone};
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

struct ThisPhone(AndroidApp);

impl Device for ThisPhone {
    fn read(&self, follows_tilt: bool) -> Phone {
        FOLLOWS_TILT.store(follows_tilt, Ordering::Relaxed);
        let night = self.0.config().ui_mode_night() == UiModeNight::Yes;
        update(|p| p.night = night);
        *PHONE.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What Back does in most apps. Closing the window instead would leave an empty screen behind:
    /// eframe then waits for the window to be destroyed, which Android never reports.
    fn leave(&self) {
        // SAFETY: both pointers belong to the running activity, and the reference is only borrowed.
        let left = unsafe { JavaVM::from_raw(self.0.vm_as_ptr().cast()) }.attach_current_thread(|env| {
            let activity = unsafe { JObject::from_raw(env, self.0.activity_as_ptr().cast()) };
            env.call_method(&activity, jni_str!("moveTaskToBack"), jni_sig!((bool) -> bool), &[true.into()])?;
            jni::errors::Result::Ok(())
        });
        if let Err(e) = left {
            eprintln!("could not leave: {e}");
        }
    }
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
    let device = ThisPhone(android);
    let run = eframe::run_native(
        "MoBe Water Sim",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc, Some(Box::new(device)))?))),
    );
    // Shows up in logcat. It should never get here: Back only puts the app in the background.
    match run {
        Ok(()) => eprintln!("the window closed"),
        Err(e) => eprintln!("{e}"),
    }
}
