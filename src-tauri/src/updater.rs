//! Updates from the GitHub releases.
//!
//! The release workflow publishes `latest.json` next to the installers; the
//! updater reads it, downloads the installer for this platform, checks its
//! signature against the public key in tauri.conf.json (plugins.updater), and
//! installs it. An update that isn't signed with the project's key is refused.
//!
//! With "Install updates automatically" on, the app looks every few hours and
//! installs what it finds, then restarts. "Check for updates" does the same once.
//! Linux .deb/.rpm installs need the system password (pkexec) to update, so for
//! them the automatic check only says an update is out; the button installs it.

use crate::i18n::tf;
use crate::settings::log;
use serde::Serialize;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

/// After start-up, so signing in or waking isn't slowed down.
const FIRST_CHECK: Duration = Duration::from_secs(120);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// How often the clock is looked at. Wall-clock time, so hours spent asleep count.
const TICK: Duration = Duration::from_secs(15 * 60);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "result", content = "version")]
pub enum Outcome {
    UpToDate,
    /// Installed; the app is about to restart.
    Installing(String),
    /// Found, but not installed: a development build, or (automatic check) a
    /// Linux package that needs the password to update.
    Available(String),
}

/// Whether this copy can install an update over itself.
pub fn can_self_update() -> bool {
    if cfg!(debug_assertions) {
        return false;
    }
    // A build run straight from the project (target/release) isn't installed.
    let exe = std::env::current_exe().unwrap_or_default();
    if exe.as_os_str().is_empty() || exe.components().any(|c| c.as_os_str() == "target") {
        return false;
    }
    // On Linux: the AppImage, or the .deb/.rpm package's copy in /usr.
    cfg!(any(windows, target_os = "macos")) || is_appimage() || exe.starts_with("/usr")
}

/// Whether an update can go in without asking anything (no password prompt).
pub fn installs_quietly() -> bool {
    can_self_update() && (cfg!(any(windows, target_os = "macos")) || is_appimage())
}

fn is_appimage() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_some()
}

static LAST_CHECK: Mutex<Option<SystemTime>> = Mutex::new(None);
static BUSY: Mutex<bool> = Mutex::new(false);

/// Looks for an update and, if this copy can (and `install`), installs it and restarts.
pub async fn check(app: &AppHandle, reason: &str, install: bool) -> Result<Outcome, String> {
    {
        let mut busy = BUSY.lock().unwrap();
        if *busy {
            return Ok(Outcome::UpToDate);
        }
        *busy = true;
    }
    let result = run(app, reason, install).await;
    *BUSY.lock().unwrap() = false;
    *LAST_CHECK.lock().unwrap() = Some(SystemTime::now());
    if let Err(e) = &result {
        log(format!("update: check failed ({reason}): {e}"));
    }
    result.map_err(|e| tf("error.update", &[("error", &e)]))
}

async fn run(app: &AppHandle, reason: &str, install: bool) -> Result<Outcome, String> {
    let update = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    let Some(update) = update else {
        log(format!("update: up to date ({reason})"));
        return Ok(Outcome::UpToDate);
    };
    let version = update.version.clone();
    if !install || !can_self_update() {
        log(format!("update: {version} is available ({reason}), not installing it now"));
        let _ = app.emit("update-available", &version);
        return Ok(Outcome::Available(version));
    }
    log(format!("update: installing {version} ({reason})"));
    let _ = app.emit("update-installing", &version);
    update.download_and_install(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
    log(format!("update: installed {version}, restarting"));
    // On Windows the installer has closed the app and starts the new version
    // itself; elsewhere, restart into it.
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        app.restart();
    });
    Ok(Outcome::Installing(version))
}

/// The automatic checks, while the setting is on.
pub async fn run_in_background(app: AppHandle, enabled: impl Fn(&AppHandle) -> bool) {
    tokio::time::sleep(FIRST_CHECK).await;
    loop {
        let due = LAST_CHECK
            .lock()
            .unwrap()
            .map_or(true, |t| t.elapsed().map_or(true, |e| e >= EVERY));
        if due && enabled(&app) && can_self_update() {
            let _ = check(&app, "automatic", installs_quietly()).await;
        }
        tokio::time::sleep(TICK).await;
    }
}
