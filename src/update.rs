//! Finds newer versions on GitHub and installs them.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};
use std::{fs, io, thread};

/// The version of the app, such as 0.7.0.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// An app that stays open looks again after this long.
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);
/// And after this long if GitHub couldn't be reached, for example because the phone was still offline.
const RETRY: Duration = Duration::from_secs(10 * 60);

/// What updating needs from the computer or phone. It is called from threads of its own.
pub trait System: Send + Sync + 'static {
    /// How the name of the right file in a release ends.
    fn asset(&self) -> &'static str;
    /// Where to put the download.
    fn file(&self) -> PathBuf;
    fn read(&self, url: &str) -> Result<String, String>;
    fn save(&self, url: &str, to: &Path) -> Result<(), String>;
    /// Installs the downloaded file, which has been checked.
    fn install(&self, file: &Path) -> Result<Installed, String>;
    /// Removes what the last update left behind.
    fn tidy(&self);
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Installed {
    /// The new version is in place and starts once the app has closed.
    Restart,
    /// The phone asks for permission, and closes the app itself.
    Asked,
}

/// A newer version.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// The page about it.
    pub page: String,
    url: String,
    size: u64,
    sha256: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// Not looked yet, or couldn't at start-up, which isn't worth a message.
    Unknown,
    Checking,
    CheckFailed(String),
    UpToDate,
    Available(Release),
    Downloading(Release),
    UpdateFailed(Release, String),
    /// Close the app now.
    Restart,
}

#[derive(Clone)]
pub struct Updater {
    system: Arc<dyn System>,
    state: Arc<Mutex<State>>,
    checked: Option<SystemTime>,
}

impl Updater {
    pub fn new(system: Arc<dyn System>) -> Self {
        let tidying = system.clone();
        thread::spawn(move || tidying.tidy());
        Self { system, state: Arc::new(Mutex::new(State::Unknown)), checked: None }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn state(&self) -> State {
        self.lock().clone()
    }

    /// Looks for a newer version if it has been a day, without a word if that fails.
    pub fn check_daily(&mut self) {
        let pause = if matches!(*self.lock(), State::Unknown | State::CheckFailed(_)) { RETRY } else { EVERY };
        let recent = |t: SystemTime| t.elapsed().is_ok_and(|e| e < pause);
        if !self.checked.is_some_and(recent) {
            self.check(false);
        }
    }

    /// Looks for a newer version. `asked`: the user wants to hear if that fails.
    pub fn check(&mut self, asked: bool) {
        self.checked = Some(SystemTime::now());
        {
            let mut state = self.lock();
            if matches!(*state, State::Checking | State::Downloading(_) | State::Restart) {
                return;
            }
            *state = State::Checking;
        }
        let this = self.clone();
        thread::spawn(move || {
            let found = this.look();
            *this.lock() = match found {
                Ok(Some(release)) => State::Available(release),
                Ok(None) => {
                    let _ = fs::remove_file(this.system.file()); // the phone's last update
                    State::UpToDate
                }
                Err(e) => {
                    eprintln!("update check: {e}");
                    if asked { State::CheckFailed(e) } else { State::Unknown }
                }
            };
        });
    }

    fn look(&self) -> Result<Option<Release>, String> {
        let url = format!("{}/releases/latest", REPOSITORY.replace("github.com/", "api.github.com/repos/"));
        newer(&self.system.read(&url)?, self.system.asset(), VERSION)
    }

    /// Downloads and installs the version that was found.
    pub fn update(&self) {
        let release = {
            let mut state = self.lock();
            let (State::Available(release) | State::UpdateFailed(release, _)) = &*state else { return };
            let release = release.clone();
            *state = State::Downloading(release.clone());
            release
        };
        let this = self.clone();
        thread::spawn(move || {
            let done = this.fetch(&release).and_then(|file| this.system.install(&file));
            *this.lock() = match done {
                Ok(Installed::Restart) => State::Restart,
                // Still there to press again, in case the answer was no.
                Ok(Installed::Asked) => State::Available(release),
                Err(e) => {
                    eprintln!("update: {e}");
                    State::UpdateFailed(release, e)
                }
            };
        });
    }

    fn fetch(&self, release: &Release) -> Result<PathBuf, String> {
        let file = self.system.file();
        // It may still be there from a time when the phone wasn't allowed to install it.
        if !is_intact(&file, release) {
            self.system.save(&release.url, &file)?;
            if !is_intact(&file, release) {
                let _ = fs::remove_file(&file);
                return Err("The download was damaged.".into());
            }
        }
        Ok(file)
    }

    /// How much of the download has arrived, 0 to 1.
    pub fn progress(&self, release: &Release) -> f32 {
        let have = fs::metadata(self.system.file()).map_or(0, |m| m.len());
        (have as f32 / release.size.max(1) as f32).min(1.0)
    }
}

fn is_intact(file: &Path, release: &Release) -> bool {
    let mut hash = Sha256::new();
    let read = fs::File::open(file).and_then(|mut f| io::copy(&mut f, &mut hash));
    read.is_ok() && hash.finalize().iter().map(|b| format!("{b:02x}")).collect::<String>() == release.sha256
}

/// Reads GitHub's description of the latest release. None if it isn't newer, or has no file for this system
/// yet: GitHub adds the files some minutes after a release is published.
fn newer(latest: &str, asset: &str, than: &str) -> Result<Option<Release>, String> {
    #[derive(Deserialize)]
    struct Latest {
        tag_name: String,
        assets: Vec<Asset>,
    }
    #[derive(Deserialize)]
    struct Asset {
        name: String,
        size: u64,
        digest: Option<String>,
    }
    let latest: Latest = serde_json::from_str(latest).map_err(|_| "GitHub gave an answer that makes no sense.")?;
    let version = latest.tag_name.trim_start_matches('v');
    let (Some(new), Some(old)) = (numbers(version), numbers(than)) else { return Ok(None) };
    if new <= old {
        return Ok(None);
    }
    let Some(file) = latest.assets.into_iter().find(|a| a.name.ends_with(asset)) else { return Ok(None) };
    let Some(sha256) = file.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) else { return Ok(None) };
    Ok(Some(Release {
        version: version.into(),
        page: format!("{REPOSITORY}/releases/tag/{}", latest.tag_name),
        url: format!("{REPOSITORY}/releases/download/{}/{}", latest.tag_name, file.name),
        size: file.size,
        sha256: sha256.to_lowercase(),
    }))
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Result<Vec<u32>, _> = version.split('.').map(str::parse).collect();
    parts.ok()?.try_into().ok()
}

/// A program of a single file, which replaces itself.
#[cfg(not(target_os = "android"))]
pub mod desktop {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use ureq::tls::{RootCerts, TlsConfig};

    pub struct Desktop {
        program: PathBuf,
        updated: AtomicBool,
    }

    impl Desktop {
        /// None where releases have no file for this system, or the program can't tell where it is.
        pub fn new() -> Option<Self> {
            let program = std::env::current_exe().ok().filter(|_| cfg!(windows))?;
            Some(Self { program, updated: AtomicBool::new(false) })
        }

        /// Starts the new version if there is one. Call this last, when the settings have been saved.
        pub fn restart(&self) {
            if self.updated.load(Ordering::SeqCst) {
                let _ = std::process::Command::new(&self.program).spawn();
            }
        }

        fn beside(&self, ending: &str) -> PathBuf {
            let mut name = self.program.clone().into_os_string();
            name.push(ending);
            name.into()
        }

        fn get(&self, url: &str) -> Result<ureq::Body, String> {
            // The system's own certificates, so that it works behind a company's or virus scanner's proxy.
            let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .tls_config(tls)
                .https_only(true)
                .user_agent(concat!("mobe-water-sim/", env!("CARGO_PKG_VERSION")))
                .timeout_connect(Some(Duration::from_secs(20)))
                .timeout_recv_response(Some(Duration::from_secs(30)))
                .timeout_global(Some(Duration::from_secs(30 * 60)))
                .build()
                .into();
            match agent.get(url).call() {
                Ok(answer) => Ok(answer.into_body()),
                Err(ureq::Error::StatusCode(code)) => Err(format!("GitHub answered with error {code}.")),
                Err(e) => Err(format!("Couldn't reach GitHub ({e}).")),
            }
        }
    }

    impl System for Desktop {
        fn asset(&self) -> &'static str {
            "-windows-x64.exe"
        }

        fn file(&self) -> PathBuf {
            self.beside(".new")
        }

        fn read(&self, url: &str) -> Result<String, String> {
            self.get(url)?.read_to_string().map_err(|e| format!("Couldn't reach GitHub ({e})."))
        }

        fn save(&self, url: &str, to: &Path) -> Result<(), String> {
            let mut file = fs::File::create(to).map_err(|e| format!("Can't write to the app's folder ({e})."))?;
            io::copy(&mut self.get(url)?.into_reader(), &mut file)
                .map_err(|e| format!("The download broke off ({e})."))?;
            Ok(())
        }

        /// Windows doesn't let go of the file of a running program, but it does allow renaming it.
        fn install(&self, file: &Path) -> Result<Installed, String> {
            let old = self.beside(".old");
            let _ = fs::remove_file(&old);
            let replaced = fs::rename(&self.program, &old).and_then(|()| {
                fs::rename(file, &self.program).inspect_err(|_| {
                    let _ = fs::rename(&old, &self.program);
                })
            });
            replaced.map_err(|e| format!("Couldn't replace the app's file ({e})."))?;
            self.updated.store(true, Ordering::SeqCst);
            Ok(Installed::Restart)
        }

        fn tidy(&self) {
            let _ = fs::remove_file(self.file());
            // The old version may take a moment to close.
            for _ in 0..20 {
                match fs::remove_file(self.beside(".old")) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => thread::sleep(Duration::from_millis(500)),
                    _ => break,
                }
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::process::Command;

        #[test]
        fn trial_real_download() {
            let folder = std::env::temp_dir().join("mobe-trial");
            fs::create_dir_all(&folder).unwrap();
            let program = folder.join("app.exe");
            fs::write(&program, "old").unwrap();
            let system = Arc::new(Desktop { program: program.clone(), updated: AtomicBool::new(false) });
            let mut updater = Updater::new(system);
            let wait = |u: &Updater| loop {
                match u.state() {
                    State::Checking | State::Downloading(_) => thread::sleep(Duration::from_millis(50)),
                    s => return s,
                }
            };
            updater.check(true);
            let found = wait(&updater);
            println!("{found:?}");
            assert!(matches!(found, State::Available(_)));
            updater.update();
            let done = wait(&updater);
            println!("{done:?} {}", fs::metadata(&program).unwrap().len());
            assert_eq!(done, State::Restart);
        }

        /// Runs a copy of this test program, which replaces its own file while it runs.
        #[test]
        fn a_running_program_replaces_itself() {
            const COPY: &str = "MOBE_TEST_COPY";
            if std::env::var_os(COPY).is_some() {
                let desktop = Desktop { program: std::env::current_exe().unwrap(), updated: AtomicBool::new(false) };
                fs::write(desktop.file(), "the new version").unwrap();
                assert_eq!(desktop.install(&desktop.file()), Ok(Installed::Restart));
                return;
            }
            let folder = std::env::temp_dir().join(format!("mobe-update-{}", std::process::id()));
            fs::create_dir_all(&folder).unwrap();
            let program = folder.join("app.exe");
            fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
            let done = Command::new(&program).arg("a_running_program_replaces_itself").env(COPY, "1").output().unwrap();
            assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stdout));
            assert_eq!(fs::read_to_string(&program).unwrap(), "the new version");
            let desktop = Desktop { program, updated: AtomicBool::new(false) };
            assert!(desktop.beside(".old").exists());
            desktop.tidy();
            assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
            fs::remove_dir_all(folder).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    const GOOD: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"; // of "hello"

    fn latest(tag: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name": "{tag}", "draft": false, "assets": [
                {{"name": "MoBeWaterSim-android.apk", "size": 9, "digest": "sha256:00"}},
                {{"name": "MoBeWaterSim-windows-x64.exe", "size": 5, "digest": "sha256:{digest}"}}]}}"#
        )
    }

    #[test]
    fn finds_only_newer_versions_with_the_right_file() {
        let found = |tag: &str, asset: &str| newer(&latest(tag, GOOD), asset, "0.9.2").unwrap();
        for tag in ["v0.9.2", "v0.9.1", "v0.8.30", "nightly", "v0.10"] {
            assert_eq!(found(tag, ".exe"), None, "{tag}");
        }
        assert_eq!(found("v0.10.0", ".dmg"), None);
        let release = found("v0.10.0", ".exe").unwrap();
        assert_eq!((release.version.as_str(), release.size, release.sha256.as_str()), ("0.10.0", 5, GOOD));
        assert_eq!(release.url, format!("{REPOSITORY}/releases/download/v0.10.0/MoBeWaterSim-windows-x64.exe"));
        assert!(newer("<html>", ".exe", "0.9.2").is_err());
    }

    struct Pretend {
        file: PathBuf,
        digest: &'static str,
        downloads: AtomicU32,
    }

    impl System for Pretend {
        fn asset(&self) -> &'static str {
            ".exe"
        }
        fn file(&self) -> PathBuf {
            self.file.clone()
        }
        fn read(&self, url: &str) -> Result<String, String> {
            assert_eq!(url, "https://api.github.com/repos/MoBeReal/mobe-water-sim/releases/latest");
            Ok(latest("v999.0.0", self.digest))
        }
        fn save(&self, _url: &str, to: &Path) -> Result<(), String> {
            self.downloads.fetch_add(1, Ordering::SeqCst);
            fs::write(to, "hello").map_err(|e| e.to_string())
        }
        fn install(&self, file: &Path) -> Result<Installed, String> {
            assert_eq!(fs::read_to_string(file).unwrap(), "hello");
            Ok(Installed::Asked)
        }
        fn tidy(&self) {}
    }

    /// Waits until a check or download has ended.
    fn settled(updater: &Updater) -> State {
        loop {
            match updater.state() {
                State::Checking | State::Downloading(_) => thread::sleep(Duration::from_millis(5)),
                state => return state,
            }
        }
    }

    #[test]
    fn installs_a_good_download_and_refuses_a_damaged_one() {
        for (name, digest) in [("good", GOOD), ("bad", "1234")] {
            let file = std::env::temp_dir().join(format!("mobe-{name}-{}", std::process::id()));
            let system = Arc::new(Pretend { file: file.clone(), digest, downloads: AtomicU32::new(0) });
            let mut updater = Updater::new(system.clone());
            updater.check_daily();
            let State::Available(release) = settled(&updater) else { panic!("{:?}", updater.state()) };
            assert_eq!(release.version, "999.0.0");
            updater.update();
            if name == "good" {
                assert_eq!(settled(&updater), State::Available(release));
                updater.update(); // needs no second download
                settled(&updater);
                assert_eq!(system.downloads.load(Ordering::SeqCst), 1);
                fs::remove_file(file).unwrap();
            } else {
                assert!(matches!(settled(&updater), State::UpdateFailed(..)));
                assert!(!file.exists());
            }
        }
    }
}
