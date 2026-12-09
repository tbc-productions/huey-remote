mod automation;
mod discovery;
mod i18n;
mod power;
mod settings;
mod syncbox;
mod tv;
mod updater;
mod video;

use i18n::{t, tf};
use power::PowerEvent;
use serde::{Deserialize, Serialize};
use serde_json::json;
use settings::{log, Settings};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use syncbox::{BoxStatus, DeviceInfo, SyncBox, INPUTS};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WindowEvent, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

const TRAY_ID: &str = "main";
const AUTOSTART_ARG: &str = "--autostart";

struct Core {
    settings: Mutex<Settings>,
    settings_path: PathBuf,
    pair_cancel: AtomicBool,
    /// Bumped to cancel an in-flight power-on retry loop.
    power_gen: AtomicU64,
    /// Whether the OS has the screens on (Windows reports this; assumed on elsewhere).
    display_on: AtomicBool,
    /// A video-output reset is in progress.
    fixing_video: AtomicBool,
    last_video_fix: Mutex<Option<Instant>>,
    /// Mica (Windows 11) or vibrancy (macOS) is behind the page.
    effects: AtomicBool,
}

fn core(app: &AppHandle) -> tauri::State<'_, Core> {
    app.state::<Core>()
}

fn snapshot(app: &AppHandle) -> Settings {
    core(app).settings.lock().unwrap().clone()
}

fn update_settings_with(app: &AppHandle, f: impl FnOnce(&mut Settings)) {
    let c = core(app);
    let s = {
        let mut s = c.settings.lock().unwrap();
        f(&mut s);
        s.save(&c.settings_path);
        s.clone()
    };
    refresh_tray(app, &s);
    let _ = app.emit("settings-changed", view(app, &s));
}

fn client(app: &AppHandle, timeout: Duration) -> Result<SyncBox, String> {
    let s = snapshot(app);
    if !s.is_paired() {
        return Err(t("error.notPaired"));
    }
    SyncBox::new(s.host.as_deref().unwrap_or_default(), s.token.as_deref(), timeout)
}

// ------------------------------------------------------------------ view model

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SettingsView {
    paired: bool,
    host: Option<String>,
    device_name: Option<String>,
    pc_input: String,
    pc_input_chosen: bool,
    switch_on_power_on: bool,
    tv_on_at_power_on: bool,
    tv_off_at_power_off: bool,
    respect_other_inputs: bool,
    auto_update: bool,
    can_self_update: bool,
    installs_quietly: bool,
    version: String,
    fix_lost_video: bool,
    can_fix_video: bool,
    effects: bool,
    autostart: bool,
    input_names: BTreeMap<String, String>,
    platform: &'static str,
    /// The TV controlled over the network; its key stays on this side.
    tv: Option<TvView>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct TvView {
    brand: tv::Brand,
    name: String,
    model: String,
    host: String,
    tested: bool,
}

fn view(app: &AppHandle, s: &Settings) -> SettingsView {
    SettingsView {
        paired: s.is_paired(),
        host: s.host.clone(),
        device_name: s.device_name.clone(),
        pc_input: s.pc_input.clone(),
        pc_input_chosen: s.pc_input_chosen,
        switch_on_power_on: s.switch_on_power_on,
        tv_on_at_power_on: s.tv_on_at_power_on,
        tv_off_at_power_off: s.tv_off_at_power_off,
        respect_other_inputs: s.respect_other_inputs,
        auto_update: s.auto_update,
        can_self_update: updater::can_self_update(),
        installs_quietly: updater::installs_quietly(),
        version: app.package_info().version.to_string(),
        fix_lost_video: s.fix_lost_video,
        can_fix_video: video::SUPPORTED,
        effects: core(app).effects.load(Ordering::SeqCst),
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        input_names: s.input_names.clone(),
        platform: std::env::consts::OS,
        tv: s.tv.as_ref().map(|t| TvView {
            brand: t.brand,
            name: t.name.clone(),
            model: t.model.clone(),
            host: t.host.clone(),
            tested: t.brand.tested(),
        }),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsPatch {
    pc_input: Option<String>,
    pc_input_chosen: Option<bool>,
    switch_on_power_on: Option<bool>,
    tv_on_at_power_on: Option<bool>,
    tv_off_at_power_off: Option<bool>,
    respect_other_inputs: Option<bool>,
    auto_update: Option<bool>,
    fix_lost_video: Option<bool>,
    autostart: Option<bool>,
}

// ------------------------------------------------------------------ commands

#[tauri::command]
async fn check_for_updates(app: AppHandle) -> Result<updater::Outcome, String> {
    updater::check(&app, "manual", true).await
}

#[tauri::command]
fn get_settings(app: AppHandle) -> SettingsView {
    view(&app, &snapshot(&app))
}

#[tauri::command]
fn update_settings(app: AppHandle, patch: SettingsPatch) -> Result<SettingsView, String> {
    if let Some(on) = patch.autostart {
        let al = app.autolaunch();
        let r = if on { al.enable() } else { al.disable() };
        r.map_err(|e| tf("error.autostart", &[("error", &e.to_string())]))?;
    }
    if let Some(i) = &patch.pc_input {
        if !INPUTS.contains(&i.as_str()) {
            return Err(tf("error.unknownInput", &[("input", i.as_str())]));
        }
    }
    update_settings_with(&app, |s| {
        if let Some(v) = patch.pc_input {
            s.pc_input = v;
        }
        if let Some(v) = patch.pc_input_chosen {
            s.pc_input_chosen = v;
        }
        if let Some(v) = patch.switch_on_power_on {
            s.switch_on_power_on = v;
        }
        if let Some(v) = patch.tv_on_at_power_on {
            s.tv_on_at_power_on = v;
        }
        if let Some(v) = patch.tv_off_at_power_off {
            s.tv_off_at_power_off = v;
        }
        if let Some(v) = patch.respect_other_inputs {
            s.respect_other_inputs = v;
        }
        if let Some(v) = patch.auto_update {
            s.auto_update = v;
        }
        if let Some(v) = patch.fix_lost_video {
            s.fix_lost_video = v;
        }
    });
    Ok(view(&app, &snapshot(&app)))
}

#[tauri::command]
async fn discover() -> Result<Vec<DeviceInfo>, String> {
    discovery::discover(Duration::from_secs(4)).await
}

#[tauri::command]
async fn probe(host: String) -> Result<DeviceInfo, String> {
    SyncBox::new(&host, None, Duration::from_secs(5))?.device().await
}

#[tauri::command]
async fn pair(app: AppHandle, host: String) -> Result<SettingsView, String> {
    core(&app).pair_cancel.store(false, Ordering::SeqCst);
    let anon = SyncBox::new(&host, None, Duration::from_secs(5))?;
    let device = anon.device().await?;
    let instance = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| format!("Huey Remote ({})", std::env::consts::OS));
    let token = anon
        .register(&instance, Duration::from_secs(45), &core(&app).pair_cancel)
        .await
        .inspect_err(|e| log(format!("pairing with {host} failed: {e}")))?;
    log(format!("paired with {} at {host}", device.name));

    let names = match SyncBox::new(&host, Some(&token), Duration::from_secs(5))?.status().await {
        Ok(st) => input_names(&st),
        Err(_) => BTreeMap::new(),
    };
    update_settings_with(&app, |s| {
        s.host = Some(host.trim().to_string());
        s.token = Some(token);
        s.device_name = Some(device.name.clone());
        s.device_id = Some(device.unique_id.clone()).filter(|i| !i.is_empty());
        s.input_names = names;
        s.pc_input_chosen = false; // ask which input this PC is on
    });
    Ok(view(&app, &snapshot(&app)))
}

#[tauri::command]
fn cancel_pair(app: AppHandle) {
    core(&app).pair_cancel.store(true, Ordering::SeqCst);
}

#[tauri::command]
fn forget(app: AppHandle) -> SettingsView {
    update_settings_with(&app, |s| {
        s.host = None;
        s.token = None;
        s.device_name = None;
        s.device_id = None;
        s.input_names.clear();
    });
    log("forgot Sync Box");
    view(&app, &snapshot(&app))
}

#[tauri::command]
async fn discover_tvs() -> Result<Vec<tv::FoundTv>, String> {
    tv::discover(Duration::from_secs(3)).await
}

/// `key`: Sony's pre-shared key. LG and Samsung show a prompt on the TV instead.
#[tauri::command]
async fn connect_tv(app: AppHandle, found: tv::FoundTv, key: Option<String>) -> Result<SettingsView, String> {
    let cfg = tv::connect(&found, key)
        .await
        .inspect_err(|e| log(format!("connecting to {:?} TV at {} failed: {e}", found.brand, found.host)))?;
    log(format!(
        "connected to {:?} TV {} at {}{}",
        cfg.brand,
        cfg.model,
        cfg.host,
        if cfg.mac.is_some() { " (Wake-on-LAN ready)" } else { "" }
    ));
    update_settings_with(&app, |s| s.tv = Some(cfg));
    Ok(view(&app, &snapshot(&app)))
}

#[tauri::command]
fn forget_tv(app: AppHandle) -> SettingsView {
    update_settings_with(&app, |s| s.tv = None);
    log("forgot TV");
    view(&app, &snapshot(&app))
}

#[tauri::command]
async fn tv_status(app: AppHandle) -> Option<tv::TvPower> {
    let tv = snapshot(&app).tv?;
    let power = tv::power_status(&tv).await;
    // Connected before the MAC could be read: pick it up now, for Wake-on-LAN.
    if tv.mac.is_none() && power == tv::TvPower::On {
        if let Some(mac) = tv::learn_mac(&tv).await {
            log(format!("TV MAC learnt ({mac}): Wake-on-LAN ready"));
            update_settings_with(&app, |s| {
                if let Some(t) = s.tv.as_mut().filter(|t| t.host == tv.host) {
                    t.mac = Some(mac);
                }
            });
        }
    }
    Some(power)
}

/// Every user-facing string for the window, in the system language.
#[tauri::command]
fn ui_strings() -> serde_json::Value {
    json!({ "locale": i18n::locale(), "messages": i18n::messages() })
}

#[tauri::command]
async fn status(app: AppHandle) -> Result<BoxStatus, String> {
    let st = client(&app, Duration::from_secs(4))?.status().await?;
    let names = input_names(&st);
    let s = snapshot(&app);
    let name_changed = !st.name.is_empty() && s.device_name.as_deref() != Some(&st.name);
    if (!names.is_empty() && names != s.input_names) || name_changed {
        let name = st.name.clone();
        update_settings_with(&app, |s| {
            if !names.is_empty() {
                s.input_names = names;
            }
            if !name.is_empty() {
                s.device_name = Some(name);
            }
        });
    }
    Ok(st)
}

#[tauri::command]
async fn switch_input(app: AppHandle, input: String) -> Result<(), String> {
    perform(&app, Action::Input(input)).await
}

#[tauri::command]
async fn switch_to_pc(app: AppHandle) -> Result<(), String> {
    let input = snapshot(&app).pc_input;
    perform(&app, Action::Input(input)).await
}

#[tauri::command]
async fn set_power(app: AppHandle, on: bool) -> Result<(), String> {
    perform(&app, if on { Action::On } else { Action::Off }).await
}

#[tauri::command]
async fn set_mode(app: AppHandle, mode: String) -> Result<(), String> {
    perform(&app, Action::Mode(mode)).await
}

#[tauri::command]
async fn set_brightness(app: AppHandle, value: i64) -> Result<(), String> {
    perform(&app, Action::Brightness(value.clamp(0, 200))).await
}

/// "Reconnect PC video": reset this PC's output now, whatever the box reports.
#[tauri::command]
async fn reconnect_video(app: AppHandle) -> Result<bool, String> {
    recover_video(&app, "manual", true).await
}

#[tauri::command]
fn open_log() -> Result<(), String> {
    let path = settings::log_path().ok_or_else(|| t("error.noLog"))?;
    if !path.exists() {
        log("log opened");
    }
    #[cfg(windows)]
    let cmd = ("notepad", vec![path.as_os_str()]);
    #[cfg(target_os = "macos")]
    let cmd = ("open", vec![std::ffi::OsStr::new("-t"), path.as_os_str()]);
    #[cfg(target_os = "linux")]
    let cmd = ("xdg-open", vec![path.as_os_str()]);
    std::process::Command::new(cmd.0).args(cmd.1).spawn().map(|_| ()).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------ actions

enum Action {
    Input(String),
    On,
    Off,
    Mode(String),
    Brightness(i64),
}

async fn perform(app: &AppHandle, action: Action) -> Result<(), String> {
    let c = client(app, Duration::from_secs(5))?;
    let video_check_after = match &action {
        Action::Input(i) => *i == snapshot(app).pc_input,
        Action::On => true,
        _ => false,
    };
    let (label, result) = match action {
        Action::Input(i) => (format!("switch to {i}"), c.switch_input(&i).await),
        Action::On => ("power on".into(), power_both(&c, snapshot(app).tv.as_ref(), true).await),
        Action::Off => ("power off".into(), power_both(&c, snapshot(app).tv.as_ref(), false).await),
        Action::Mode(m) => (format!("mode {m}"), c.execute(json!({ "mode": m })).await),
        Action::Brightness(b) => (format!("brightness {b}"), c.execute(json!({ "brightness": b })).await),
    };
    match &result {
        Ok(()) => log(format!("ok: {label}")),
        Err(e) => log(format!("failed: {label}: {e}")),
    }
    if result.is_ok() && video_check_after {
        check_video_soon(app, Duration::from_secs(10), "after switching");
    }
    let _ = app.emit("box-changed", ());
    result
}

/// The box, and the TV too when one is connected, at the same time. The box goes
/// first in the error: without it the TV has no picture anyway.
async fn power_both(c: &SyncBox, tv: Option<&tv::TvConfig>, on: bool) -> Result<(), String> {
    let the_box = async {
        if on {
            c.power_on().await
        } else {
            c.power_off().await
        }
    };
    let the_tv = async {
        match tv {
            Some(tv) if on => Some(tv::power_on(tv).await),
            Some(tv) => Some(tv::power_off(tv).await),
            None => None,
        }
    };
    let (b, t) = futures::join!(the_box, the_tv);
    match &t {
        Some(Ok(())) => log(format!("ok: TV power {}", if on { "on" } else { "off" })),
        Some(Err(e)) => log(format!("failed: TV power {}: {e}", if on { "on" } else { "off" })),
        None => {}
    }
    b.and(t.unwrap_or(Ok(())))
}

fn spawn_action(app: &AppHandle, action: Action) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = perform(&app, action).await {
            let _ = app.emit("action-error", e);
        }
    });
}

fn input_names(st: &BoxStatus) -> BTreeMap<String, String> {
    st.inputs
        .iter()
        .filter(|i| !i.name.is_empty())
        .map(|i| (i.id.clone(), i.name.clone()))
        .collect()
}

/// After sign-in or wake the network is often not up yet: retry for two minutes.
/// If the box's address changed (DHCP), find it again by its unique id.
async fn power_on_sequence(app: AppHandle, reason: &'static str) {
    let s = snapshot(&app);
    if automation::wake(&s, None) == automation::Wake::Nothing {
        return;
    }
    let generation = core(&app).power_gen.fetch_add(1, Ordering::SeqCst) + 1;

    let deadline = Instant::now() + Duration::from_secs(120);
    let mut attempt = 0u32;
    loop {
        if core(&app).power_gen.load(Ordering::SeqCst) != generation {
            return; // superseded (e.g. went back to sleep)
        }
        attempt += 1;
        let result = match client(&app, Duration::from_secs(5)) {
            Ok(c) => {
                // Look first if someone may be watching another device. If the box
                // can't be reached, this attempt fails like the switch itself would.
                let status = if automation::wake_needs_status(&s) {
                    c.status().await.map(Some)
                } else {
                    Ok(None)
                };
                match status.map(|st| automation::wake(&s, st.as_ref())) {
                    Ok(automation::Wake::Skip(other)) => {
                        log(format!("skipped: {reason} sequence, {other} is on screen"));
                        return;
                    }
                    Ok(automation::Wake::Send(fields)) => {
                        let r = c.execute(fields).await;
                        if r.is_ok() && s.tv_on_at_power_on {
                            if let Some(tv) = &s.tv {
                                match tv::power_on(tv).await {
                                    Ok(()) => log(format!("ok: TV power on ({reason})")),
                                    Err(e) => log(format!("failed: TV power on ({reason}): {e}")),
                                }
                            }
                        }
                        r
                    }
                    Ok(automation::Wake::Nothing) => return,
                    Err(e) => Err(e),
                }
            }
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => {
                log(format!("ok: {reason} sequence after {attempt} attempt(s)"));
                check_video_soon(&app, Duration::from_secs(12), reason);
                let _ = app.emit("box-changed", ());
                return;
            }
            Err(e) if Instant::now() > deadline => {
                log(format!("failed: {reason} sequence: {e}"));
                return;
            }
            Err(_) => {}
        }
        if attempt % 5 == 0 {
            rediscover(&app).await;
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

async fn rediscover(app: &AppHandle) {
    let s = snapshot(app);
    let Some(id) = s.device_id.clone() else { return };
    if let Ok(found) = discovery::discover(Duration::from_secs(3)).await {
        if let Some(d) = found.into_iter().find(|d| d.unique_id == id) {
            if s.host.as_deref() != Some(&d.host) {
                log(format!("Sync Box moved to {}", d.host));
                update_settings_with(app, |s| s.host = Some(d.host));
            }
        }
    }
}

/// Runs on the OS notification thread. Sleep/shutdown block briefly on purpose.
fn on_power(app: &AppHandle, ev: PowerEvent) {
    log(format!("power event: {ev:?}"));
    match ev {
        PowerEvent::Sleep | PowerEvent::Shutdown => {
            core(app).power_gen.fetch_add(1, Ordering::SeqCst);
            let s = snapshot(app);
            if automation::sleep(&s, None) == automation::Sleep::Nothing {
                return;
            }
            let app2 = app.clone();
            let result = tauri::async_runtime::block_on(async move {
                let c = client(&app2, Duration::from_secs(3))?;
                tokio::time::timeout(Duration::from_secs(4), async {
                    // Only a quick look: the OS won't wait long. If the box doesn't
                    // answer in time, decide without it (the TV goes off).
                    let status = if automation::sleep_needs_status(&s) {
                        tokio::time::timeout(Duration::from_secs(2), c.status()).await.ok().and_then(Result::ok)
                    } else {
                        None
                    };
                    match automation::sleep(&s, status.as_ref()) {
                        automation::Sleep::TvOff => power_both(&c, s.tv.as_ref(), false).await.map(|()| None),
                        automation::Sleep::Skip(other) => Ok(Some(other)),
                        automation::Sleep::Nothing => Ok(None),
                    }
                })
                .await
                .unwrap_or_else(|_| Err("timeout".into()))
            });
            match result {
                Ok(None) => log("ok: TV off"),
                Ok(Some(other)) => log(format!("skipped: TV off, {other} is on screen")),
                Err(e) => log(format!("failed: TV off: {e}")),
            }
        }
        PowerEvent::Wake => {
            tauri::async_runtime::spawn(power_on_sequence(app.clone(), "wake"));
        }
        PowerEvent::DisplayOn => {
            core(app).display_on.store(true, Ordering::SeqCst);
            check_video_soon(app, Duration::from_secs(10), "screens on");
        }
        PowerEvent::DisplayOff => core(app).display_on.store(false, Ordering::SeqCst),
    }
}

// ------------------------------------------------------------------ lost-video recovery

/// Resets this PC's video output if the box is on the PC input but gets no picture.
/// With `force`, resets regardless. Returns whether the box has a picture afterwards.
async fn recover_video(app: &AppHandle, reason: &str, force: bool) -> Result<bool, String> {
    if !video::SUPPORTED {
        return Err(t("error.windowsOnly"));
    }
    let c = core(app);
    if c.fixing_video.swap(true, Ordering::SeqCst) {
        return Ok(false); // one already running
    }
    let pc = snapshot(app).pc_input;
    let check = || async move { client(app, Duration::from_secs(4))?.status().await };

    let result: Result<bool, String> = async {
        if !force {
            let st = check().await?;
            if !st.hdmi_active || st.hdmi_source != pc || st.has_video {
                return Ok(st.has_video);
            }
        }
        log(format!("video: no picture from this PC ({reason}); resetting output"));
        for bounce in [false, true] {
            tauri::async_runtime::spawn_blocking(move || video::reset_outputs(bounce))
                .await
                .map_err(|e| e.to_string())?;
            for _ in 0..4 {
                tokio::time::sleep(Duration::from_secs(2)).await;
                if let Ok(st) = check().await {
                    if st.has_video {
                        log(format!("video: picture restored ({})", st.content_specs));
                        return Ok(true);
                    }
                }
            }
        }
        log("video: still no picture after resetting");
        Ok(false)
    }
    .await;

    *c.last_video_fix.lock().unwrap() = Some(Instant::now());
    c.fixing_video.store(false, Ordering::SeqCst);
    let _ = app.emit("box-changed", ());
    result
}

fn check_video_soon(app: &AppHandle, delay: Duration, reason: &'static str) {
    if !video::SUPPORTED {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(delay).await;
        let c = core(&app);
        if snapshot(&app).fix_lost_video && c.display_on.load(Ordering::SeqCst) {
            let _ = recover_video(&app, reason, false).await;
        }
    });
}

/// Every 10 s: if the box is on the PC input and has had no picture for two checks
/// in a row while the screens should be on, reset the output (at most once a minute;
/// after three failed attempts, once every ten minutes).
async fn video_watchdog(app: AppHandle) {
    if !video::SUPPORTED {
        return;
    }
    let mut misses = 0u32;
    let mut failures = 0u32;
    loop {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let s = snapshot(&app);
        let c = core(&app);
        if !s.is_paired()
            || !s.fix_lost_video
            || !c.display_on.load(Ordering::SeqCst)
            || c.fixing_video.load(Ordering::SeqCst)
        {
            misses = 0;
            continue;
        }
        let Ok(st) = (match client(&app, Duration::from_secs(4)) {
            Ok(cl) => cl.status().await,
            Err(e) => Err(e),
        }) else {
            misses = 0;
            continue;
        };
        let pc_plugged = st
            .inputs
            .iter()
            .any(|i| i.id == s.pc_input && i.status != "unplugged");
        let lost = st.hdmi_active && st.mode != "powersave" && st.hdmi_source == s.pc_input && pc_plugged && !st.has_video;
        if !lost {
            misses = 0;
            failures = 0;
            continue;
        }
        misses += 1;
        let cooldown = Duration::from_secs(if failures >= 3 { 600 } else { 60 });
        let recent = c.last_video_fix.lock().unwrap().is_some_and(|t| t.elapsed() < cooldown);
        if misses >= 2 && !recent {
            misses = 0;
            match recover_video(&app, "no picture detected", false).await {
                Ok(true) => failures = 0,
                _ => failures += 1,
            }
        }
    }
}

// ------------------------------------------------------------------ tray & window

fn build_menu(app: &AppHandle, s: &Settings) -> tauri::Result<Menu<Wry>> {
    let paired = s.is_paired();
    let pc = MenuItem::with_id(
        app,
        "pc",
        tf("tray.switchToPc", &[("input", &s.input_label(&s.pc_input))]),
        paired,
        None::<&str>,
    )?;
    let inputs = Submenu::with_id(app, "inputs", t("tray.switchInput"), paired)?;
    for i in INPUTS {
        let label = if i == s.pc_input {
            tf("tray.pcInput", &[("input", &s.input_label(i))])
        } else {
            s.input_label(i)
        };
        inputs.append(&MenuItem::with_id(app, format!("in:{i}"), label, true, None::<&str>)?)?;
    }
    let (on_label, off_label) = if s.tv.is_some() {
        (t("power.tvOn"), t("power.tvOff"))
    } else {
        (t("power.boxOn"), t("power.boxOff"))
    };
    let on = MenuItem::with_id(app, "tv_on", on_label, paired, None::<&str>)?;
    let off = MenuItem::with_id(app, "tv_off", off_label, paired, None::<&str>)?;
    let fix = MenuItem::with_id(app, "fix_video", t("tray.reconnect"), paired, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", t("tray.open"), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", t("tray.quit"), true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &pc,
            &inputs,
            &PredefinedMenuItem::separator(app)?,
            &on,
            &off,
            &PredefinedMenuItem::separator(app)?,
            &open,
            &quit,
        ],
    )?;
    if video::SUPPORTED {
        menu.insert_items(&[&fix, &PredefinedMenuItem::separator(app)?], 5)?;
    }
    Ok(menu)
}

fn refresh_tray(app: &AppHandle, s: &Settings) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id(TRAY_ID), build_menu(app, s)) {
        let _ = tray.set_menu(Some(menu));
        let tip = match &s.device_name {
            Some(n) if s.is_paired() => tf("tray.tip", &[("name", n)]),
            _ => t("tray.tipUnpaired"),
        };
        let _ = tray.set_tooltip(Some(tip));
    }
}

/// Mica on Windows 11, sidebar vibrancy on macOS. The window is transparent on those
/// platforms (see tauri.windows/macos.conf.json); the page paints a solid background
/// itself when this returns false.
fn apply_window_effects(app: &AppHandle) -> bool {
    let Some(w) = app.get_webview_window("main") else { return false };
    #[cfg(windows)]
    {
        use tauri::window::{Effect, EffectsBuilder};
        if !is_windows_11() {
            return false;
        }
        return w.set_effects(EffectsBuilder::new().effect(Effect::Mica).build()).is_ok();
    }
    #[cfg(target_os = "macos")]
    {
        use tauri::window::{Effect, EffectState, EffectsBuilder};
        return w
            .set_effects(
                EffectsBuilder::new()
                    .effect(Effect::Sidebar)
                    .state(EffectState::FollowsWindowActiveState)
                    .build(),
            )
            .is_ok();
    }
    #[allow(unreachable_code)]
    {
        let _ = w;
        false
    }
}

#[cfg(windows)]
fn is_windows_11() -> bool {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg")
        .args(["query", r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion", "/v", "CurrentBuildNumber"])
        .creation_flags(0x0800_0000)
        .output()
        .ok()
        .and_then(|o| {
            String::from_utf8_lossy(&o.stdout)
                .split_whitespace()
                .last()
                .and_then(|n| n.parse::<u32>().ok())
        })
        .is_some_and(|build| build >= 22000)
}

fn show_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn on_menu(app: &AppHandle, id: &str) {
    match id {
        "pc" => spawn_action(app, Action::Input(snapshot(app).pc_input)),
        "tv_on" => spawn_action(app, Action::On),
        "tv_off" => spawn_action(app, Action::Off),
        "open" => show_window(app),
        "fix_video" => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = recover_video(&app, "manual", true).await {
                    let _ = app.emit("action-error", e);
                }
            });
        }
        "quit" => app.exit(0),
        other => {
            if let Some(input) = other.strip_prefix("in:") {
                spawn_action(app, Action::Input(input.to_string()));
            }
        }
    }
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let s = snapshot(app);
    let menu = build_menu(app, &s)?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .tooltip(t("app.name"))
        .menu(&menu)
        .on_menu_event(|app, ev| on_menu(app, ev.id.as_ref()))
        .on_tray_icon_event(|tray, ev| {
            let app = tray.app_handle();
            match ev {
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => {
                    if snapshot(app).is_paired() {
                        spawn_action(app, Action::Input(snapshot(app).pc_input));
                    } else {
                        show_window(app);
                    }
                }
                TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => show_window(app),
                _ => {}
            }
        });

    #[cfg(target_os = "macos")]
    {
        builder = builder
            .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template.png"))?)
            .icon_as_template(true)
            .show_menu_on_left_click(true);
    }
    #[cfg(not(target_os = "macos"))]
    {
        if let Some(icon) = app.default_window_icon() {
            builder = builder.icon(icon.clone());
        }
        builder = builder.show_menu_on_left_click(false);
    }

    builder.build(app)?;
    refresh_tray(app, &s);
    Ok(())
}

// ------------------------------------------------------------------ entry point

/// The app's earlier names, newest first: (app id, launch-at-sign-in entry).
const EARLIER_NAMES: &[(&str, &str)] = &[("app.opalsync.desktop", "Opal Sync"), ("app.huplay.desktop", "HuPlay")];

/// One-time move from an earlier name: keeps the pairing and the
/// launch-at-sign-in choice.
fn migrate_from_earlier_names(app: &AppHandle, settings_path: &std::path::Path) {
    let root = settings_path.parent().and_then(|dir| dir.parent());
    if let (Some(root), false) = (root, settings_path.exists()) {
        for (id, name) in EARLIER_NAMES {
            let old = root.join(id).join("settings.json");
            if !old.exists() {
                continue;
            }
            if let Some(dir) = settings_path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if std::fs::copy(&old, settings_path).is_ok() {
                log(format!("moved settings from {name}"));
            }
            break;
        }
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let reg = |args: &[&str]| {
            std::process::Command::new("reg")
                .args(args)
                .creation_flags(NO_WINDOW)
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        for (_, name) in EARLIER_NAMES {
            if reg(&["query", key, "/v", name]) {
                reg(&["delete", key, "/v", name, "/f"]);
                let _ = app.autolaunch().enable();
                log(format!("moved launch-at-sign-in from {name}"));
            }
        }
    }
    #[cfg(not(windows))]
    let _ = app;
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_window(app)))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec![AUTOSTART_ARG])))
        .invoke_handler(tauri::generate_handler![
            ui_strings,
            check_for_updates,
            get_settings,
            update_settings,
            discover,
            probe,
            pair,
            cancel_pair,
            forget,
            discover_tvs,
            connect_tv,
            forget_tv,
            tv_status,
            status,
            switch_input,
            switch_to_pc,
            set_power,
            set_mode,
            set_brightness,
            reconnect_video,
            open_log,
        ])
        .setup(|app| {
            let handle = app.handle().clone();

            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let config_dir = app.path().app_config_dir()?;
            let log_dir = app.path().app_log_dir().unwrap_or_else(|_| config_dir.clone());
            settings::init_log(log_dir.join("huey-remote.log"));
            let settings_path = config_dir.join("settings.json");
            migrate_from_earlier_names(&handle, &settings_path);
            let settings = Settings::load(&settings_path);
            let paired = settings.is_paired();
            app.manage(Core {
                settings: Mutex::new(settings),
                settings_path,
                pair_cancel: AtomicBool::new(false),
                power_gen: AtomicU64::new(0),
                display_on: AtomicBool::new(true),
                fixing_video: AtomicBool::new(false),
                last_video_fix: Mutex::new(None),
                effects: AtomicBool::new(false),
            });
            let fx = apply_window_effects(&handle);
            core(&handle).effects.store(fx, Ordering::SeqCst);
            tauri::async_runtime::spawn(video_watchdog(handle.clone()));
            tauri::async_runtime::spawn(updater::run_in_background(handle.clone(), |app| snapshot(app).auto_update));

            setup_tray(&handle)?;

            let h = handle.clone();
            power::start(Arc::new(move |ev| on_power(&h, ev)));

            let autostarted = std::env::args().any(|a| a == AUTOSTART_ARG);
            log(format!("started{}", if autostarted { " (autostart)" } else { "" }));
            if autostarted && paired {
                tauri::async_runtime::spawn(power_on_sequence(handle.clone(), "sign-in"));
            } else {
                show_window(&handle);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window just hides it; the app lives in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .build(tauri::generate_context!())
        .expect("error while building Huey Remote");

    app.run(|_app, event| {
        if let RunEvent::ExitRequested { api, code: None, .. } = event {
            api.prevent_exit();
        }
    });
}
