//! Starts MoBe Water Sim on Android. `MainActivity.java` passes on the tilt and the edges of the screen, and
//! downloads and installs updates.
#![cfg(target_os = "android")]

use android_activity::AndroidApp;
use android_activity::ndk::configuration::UiModeNight;
use eframe::{EframeWinitApplication, UserEvent};
use jni::objects::{JObject, JString};
use jni::{Env, JavaVM, jni_sig, jni_str};
use mobe_water_sim::app::{App, Device, Phone};
use mobe_water_sim::update::{Installed, System};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use winit::application::ApplicationHandler;
use winit::event::{DeviceEvent, DeviceId, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::platform::android::EventLoopBuilderExtAndroid;
use winit::window::WindowId;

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

#[derive(Clone)]
struct ThisPhone(AndroidApp);

impl ThisPhone {
    /// Runs something with the `MainActivity`.
    fn with_activity<T>(
        &self,
        act: impl FnOnce(&mut Env, &JObject) -> jni::errors::Result<T>,
    ) -> jni::errors::Result<T> {
        // SAFETY: both pointers belong to the running activity, and the reference is only borrowed.
        unsafe { JavaVM::from_raw(self.0.vm_as_ptr().cast()) }.attach_current_thread(|env| {
            let activity = unsafe { JObject::from_raw(env, self.0.activity_as_ptr().cast()) };
            act(env, &activity)
        })
    }
}

/// `MainActivity` answers with what went wrong, or null.
fn check(env: &mut Env, answer: JObject) -> jni::errors::Result<Result<(), String>> {
    if answer.is_null() {
        return Ok(Ok(()));
    }
    Ok(Err(env.cast_local::<JString>(answer)?.try_to_string(env)?))
}

impl System for ThisPhone {
    fn asset(&self) -> &'static str {
        "-android.apk"
    }

    /// In the folder for temporary files, where `UpdateFile.java` expects it.
    fn file(&self) -> PathBuf {
        let files = self.0.internal_data_path().unwrap_or_default();
        files.with_file_name("cache").join("update.apk")
    }

    fn read(&self, url: &str) -> Result<String, String> {
        let file = self.file().with_extension("json");
        self.save(url, &file)?;
        std::fs::read_to_string(file).map_err(|e| e.to_string())
    }

    fn save(&self, url: &str, to: &Path) -> Result<(), String> {
        let _ = to.parent().map(std::fs::create_dir_all);
        self.with_activity(|env, activity| {
            let (url, to) = (env.new_string(url)?, env.new_string(to.to_string_lossy())?);
            let sig = jni_sig!((JString, JString) -> JString);
            let answer = env.call_method(activity, jni_str!("save"), sig, &[(&url).into(), (&to).into()])?.l()?;
            check(env, answer)
        })
        .unwrap_or_else(|e| Err(e.to_string()))
    }

    fn install(&self, _file: &Path) -> Result<Installed, String> {
        self.with_activity(|env, activity| {
            let answer = env.call_method(activity, jni_str!("installUpdate"), jni_sig!(() -> JString), &[])?.l()?;
            check(env, answer)
        })
        .unwrap_or_else(|e| Err(e.to_string()))
        .map(|()| Installed::Asked)
    }

    /// The download stays while it is still to be installed; Android clears the folder when it needs the space.
    fn tidy(&self) {}
}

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
        let left = self.with_activity(|env, activity| {
            env.call_method(activity, jni_str!("moveTaskToBack"), jni_sig!((bool) -> bool), &[true.into()])?;
            Ok(())
        });
        if let Err(e) = left {
            eprintln!("could not leave: {e}");
        }
    }
}

/// Passes everything on to eframe, but nothing about the window before there is one. Android may already
/// report the focus or a changed setting by then, and eframe would take that for the end of the app.
struct Patient<'a> {
    app: EframeWinitApplication<'a>,
    has_window: bool,
    focus: Option<(WindowId, WindowEvent)>,
}

impl ApplicationHandler<UserEvent> for Patient<'_> {
    fn resumed(&mut self, events: &ActiveEventLoop) {
        self.app.resumed(events);
        self.has_window = true;
        if let Some((window, focus)) = self.focus.take() {
            self.app.window_event(events, window, focus);
        }
    }

    fn window_event(&mut self, events: &ActiveEventLoop, window: WindowId, event: WindowEvent) {
        if self.has_window {
            self.app.window_event(events, window, event);
        } else if let WindowEvent::Focused(_) = event {
            self.focus = Some((window, event));
        }
    }

    fn new_events(&mut self, events: &ActiveEventLoop, cause: StartCause) {
        self.app.new_events(events, cause);
    }

    fn user_event(&mut self, events: &ActiveEventLoop, event: UserEvent) {
        self.app.user_event(events, event);
    }

    fn device_event(&mut self, events: &ActiveEventLoop, device: DeviceId, event: DeviceEvent) {
        self.app.device_event(events, device, event);
    }

    fn about_to_wait(&mut self, events: &ActiveEventLoop) {
        self.app.about_to_wait(events);
    }

    fn suspended(&mut self, events: &ActiveEventLoop) {
        self.app.suspended(events);
    }

    fn exiting(&mut self, events: &ActiveEventLoop) {
        self.app.exiting(events);
    }

    fn memory_warning(&mut self, events: &ActiveEventLoop) {
        self.app.memory_warning(events);
    }
}

fn run(android: AndroidApp) -> eframe::Result {
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        persistence_path: android.internal_data_path().map(|p| p.join("app.ron")),
        ..Default::default()
    };
    let events = EventLoop::with_user_event().with_android_app(android.clone()).build()?;
    let device = ThisPhone(android);
    let app = eframe::create_native(
        "MoBe Water Sim",
        options,
        Box::new(|cc| {
            let app = App::new(cc, Some(Box::new(device.clone())), Some(Arc::new(device)))
                .inspect_err(|e| eprintln!("{e}"))?;
            Ok(Box::new(app))
        }),
        &events,
    );
    events.run_app(&mut Patient { app, has_window: false, focus: None })?;
    Ok(())
}

#[unsafe(no_mangle)]
fn android_main(android: AndroidApp) {
    // About half of a phone's cores are fast ones. Waiting for the slow ones would hold up every step.
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let _ = rayon::ThreadPoolBuilder::new().num_threads((cores / 2).max(2)).build_global();

    // Shows up in logcat. It should never get here: Back only puts the app in the background.
    match run(android) {
        Ok(()) => eprintln!("the window closed"),
        Err(e) => eprintln!("{e}"),
    }
}
