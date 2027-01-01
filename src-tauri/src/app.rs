//! Application state and orchestration: settings → engine, device routing,
//! global hotkeys, the tray, and the window lifecycle.
//!
//! The audio engine, hotkeys and settings all live here in the Rust process,
//! not in the UI. Closing the window to the tray destroys the webview
//! entirely (freeing its memory) while the virtual mic keeps running.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent, Wry};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};
use tauri_plugin_notification::NotificationExt;

use crate::audio::devices::{self, DeviceInfo};
use crate::audio::io::{LoopbackTarget, StreamEvent, StreamKind};
use crate::audio::mixer::CaptureSource;
use crate::audio::autotune::Reading;
use crate::audio::voice::VoiceParams;
use crate::audio::{Engine, PlayMode};
use crate::library::LibraryStore;
use crate::packs;
use crate::tools::Tools;
use crate::types::{merge_settings, AppSettings, LoopbackStatus, RouterStatus, Sound, UpdateInfo};
use crate::voices::VoiceStore;

pub const MIC_LABEL: &str = "CABLE Output (VB-Audio Virtual Cable)";

pub struct AppState {
    pub data_dir: PathBuf,
    pub resource_dir: Option<PathBuf>,
    pub settings: Mutex<AppSettings>,
    pub library: LibraryStore,
    pub voices: VoiceStore,
    /// A voice being auditioned in the editor: overrides the saved choice
    /// (and the on/off switch) until the editor closes.
    pub voice_preview: Mutex<Option<VoiceParams>>,
    pub engine: Engine,
    pub tools: Tools,
    pub http: reqwest::Client,
    pub router: Mutex<RouterStatus>,
    pub loopback: Mutex<LoopbackStatus>,
    /// A clip grabbed by hotkey, waiting for the UI's trim dialog.
    pub pending_clip: Mutex<Option<Vec<f32>>>,
    /// Epoch ms the current manual recording started, for the UI timer.
    pub record_started: Mutex<Option<f64>>,
    /// Registered global shortcut id → action ("pad:<id>", "capture:clipThat", …).
    pub hotkeys: Mutex<HashMap<u32, String>>,
    /// Serialises device (re)configuration.
    audio_refresh: Mutex<()>,
    /// "Test mic" forces hear-myself on for a few seconds.
    pub monitor_override: AtomicBool,
    pub spectrum_on: AtomicBool,
    pub window_open: AtomicBool,
    pub quitting: AtomicBool,
    tray_hint_shown: AtomicBool,
    tray_startup_item: Mutex<Option<CheckMenuItem<Wry>>>,
    pub update_info: Mutex<Option<UpdateInfo>>,
    pub pending_update: tokio::sync::Mutex<Option<tauri_plugin_updater::Update>>,
}

pub fn state(app: &AppHandle) -> tauri::State<'_, AppState> {
    app.state::<AppState>()
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}

// ── Settings ────────────────────────────────────────────────────────────────

fn load_settings(data_dir: &Path) -> AppSettings {
    std::fs::read_to_string(data_dir.join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_settings(data_dir: &Path, settings: &AppSettings) {
    let Ok(text) = serde_json::to_string_pretty(settings) else { return };
    let tmp = data_dir.join("config.json.tmp");
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, data_dir.join("config.json"));
    }
}

/// Bring over the library, sounds and settings of the Electron version the
/// first time this version runs. Nothing in the old folder is modified.
fn migrate_from_electron(data_dir: &Path) {
    if let Some(old) = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("patchbay")) {
        migrate_from(&old, data_dir);
    }
}

fn migrate_from(old: &Path, data_dir: &Path) {
    if data_dir.join("library.json").exists() || data_dir.join("config.json").exists() {
        return;
    }
    if !old.join("library.json").is_file() && !old.join("config.json").is_file() {
        return;
    }
    let _ = std::fs::create_dir_all(data_dir.join("sounds"));
    for dir in ["sounds", "bin"] {
        let Ok(entries) = std::fs::read_dir(old.join(dir)) else { continue };
        let _ = std::fs::create_dir_all(data_dir.join(dir));
        for entry in entries.flatten() {
            if entry.path().is_file() {
                let _ = std::fs::copy(entry.path(), data_dir.join(dir).join(entry.file_name()));
            }
        }
    }
    let _ = std::fs::copy(old.join("library.json"), data_dir.join("library.json"));
    if let Ok(text) = std::fs::read_to_string(old.join("config.json")) {
        if let Ok(mut settings) = serde_json::from_str::<AppSettings>(&text) {
            // Device ids were Chromium's hashed ids, meaningless to WASAPI:
            // fall back to auto-detection.
            settings.input_device_id = None;
            settings.output_device_id = None;
            settings.monitor_device_id = None;
            save_settings(data_dir, &settings);
        }
    }
    eprintln!("[migrate] imported library and settings from {}", old.display());
}

/// Push every engine-facing setting into the mixer. Cheap, so it is simply
/// re-applied in full after any change.
fn apply_engine_params(state: &AppState, s: &AppSettings) {
    {
        let mut m = state.engine.mixer();
        m.set_mic_gain(s.mic_gain.clamp(0.0, 4.0));
        m.set_clip_gain(s.clip_gain.clamp(0.0, 2.0));
        m.set_shared_gain(s.shared_gain.clamp(0.0, 2.0));
        m.set_master_gain(s.master_gain.clamp(0.0, 2.0));
        m.set_clips_to_mic(s.soundboard_to_mic);
        m.set_shared_to_mic(s.share.enabled);
        m.set_gate(s.gate_enabled, s.gate_threshold_db.clamp(-90.0, 0.0));
        m.set_mic_monitor(s.monitor_enabled || state.monitor_override.load(Ordering::SeqCst));
    }
    state.engine.set_noise_suppression(s.noise_suppression);
    // An id that no longer exists leaves the mic unchanged rather than guessing.
    let preview = *state.voice_preview.lock();
    let voice = preview.or_else(|| s.voice.enabled.then(|| state.voices.resolve(&s.voice.voice_id)).flatten());
    state.engine.set_voice(voice, s.autotune.enabled.then(|| s.autotune.sanitized()));
}

/// Re-apply the engine settings after something outside `AppSettings`
/// changed: a custom voice was edited, or the editor's audition started/ended.
pub fn refresh_engine(app: &AppHandle) {
    let st = state(app);
    let settings = st.settings.lock().clone();
    apply_engine_params(&st, &settings);
}

/// A voice hotkey was pressed. With an id: switch to that voice, or turn the
/// changer off if that voice is already on. Without: the plain on/off toggle.
pub fn voice_hotkey(app: &AppHandle, id: Option<&str>) {
    let current = state(app).settings.lock().voice.clone();
    let patch = match id {
        None => serde_json::json!({ "voice": { "enabled": !current.enabled } }),
        Some(id) if current.enabled && current.voice_id == id => {
            serde_json::json!({ "voice": { "enabled": false } })
        }
        Some(id) => serde_json::json!({ "voice": { "enabled": true, "voiceId": id } }),
    };
    apply_settings(app, &patch);
}

/// Single funnel for settings writes, so side effects (engine, devices,
/// hotkeys, startup registration, tray checkbox) stay in sync no matter
/// whether the change came from the UI or the tray menu.
pub fn apply_settings(app: &AppHandle, patch: &serde_json::Value) -> AppSettings {
    let st = state(app);
    let (prev, next) = {
        let mut guard = st.settings.lock();
        let prev = guard.clone();
        let next = merge_settings(&prev, patch);
        *guard = next.clone();
        (prev, next)
    };
    if prev == next {
        return next;
    }
    save_settings(&st.data_dir, &next);
    apply_engine_params(&st, &next);

    if prev.input_device_id != next.input_device_id
        || prev.output_device_id != next.output_device_id
        || prev.monitor_device_id != next.monitor_device_id
    {
        refresh_audio(app);
    } else if prev.share != next.share {
        sync_loopback(app);
    }
    if (prev.capture.source != next.capture.source
        || prev.capture.rolling_seconds != next.capture.rolling_seconds)
        && st.engine.mixer().capture_source().is_some()
    {
        arm_capture(app);
        sync_loopback(app);
    }
    if prev.hotkeys != next.hotkeys {
        register_hotkeys(app);
    }
    if prev.launch_on_startup != next.launch_on_startup {
        sync_autostart(app, next.launch_on_startup);
        if let Some(item) = st.tray_startup_item.lock().as_ref() {
            let _ = item.set_checked(next.launch_on_startup);
        }
    }
    let _ = app.emit("settings:changed", &next);
    // refresh_audio may have healed a device id; hand back the final state.
    let current = st.settings.lock().clone();
    current
}

fn sync_autostart(app: &AppHandle, enabled: bool) {
    let auto = app.autolaunch();
    let result = if enabled { auto.enable() } else { auto.disable() };
    if let Err(e) = result {
        eprintln!("[startup] could not update the Windows startup entry: {e}");
    }
}

// ── Device routing ──────────────────────────────────────────────────────────

fn is_cable_capture(d: &DeviceInfo) -> bool {
    d.kind == "audioinput" && d.label.to_ascii_lowercase().contains("cable output")
}

/// Software "microphones" that carry no voice of their own. Never picked
/// automatically; the user can still choose one by hand.
fn is_virtual_mic(d: &DeviceInfo) -> bool {
    let label = d.label.to_ascii_lowercase();
    is_cable_capture(d)
        || ["steam streaming", "vb-audio", "voicemeeter", "virtual"].iter().any(|k| label.contains(k))
}

/// Which microphone to open. `Ok(None)` means the Windows default.
///
/// A saved device that is still plugged in wins. Otherwise the Windows
/// default — unless that is the cable's own output (people set it as their
/// default mic so every app picks PatchBay up), because feeding the virtual
/// mic back into itself is an instant feedback loop. Then: the default
/// communications mic if it is a real one, else the first real mic.
fn choose_input(
    saved: Option<&str>,
    default_id: Option<&str>,
    comms_id: Option<&str>,
    devs: &[DeviceInfo],
) -> Result<Option<String>, ()> {
    let inputs: Vec<&DeviceInfo> = devs.iter().filter(|d| d.kind == "audioinput").collect();
    let find = |id: &str| inputs.iter().find(|d| d.device_id == id).copied();
    if let Some(d) = saved.and_then(find) {
        if !is_cable_capture(d) {
            return Ok(Some(d.device_id.clone()));
        }
    }
    let default_is_cable = default_id.and_then(find).map(is_cable_capture).unwrap_or(false);
    if !default_is_cable {
        return Ok(None);
    }
    comms_id
        .and_then(find)
        .filter(|d| !is_virtual_mic(d))
        .or_else(|| inputs.iter().find(|d| !is_virtual_mic(d)).copied())
        .or_else(|| inputs.iter().find(|d| !is_cable_capture(d)).copied())
        .map(|d| Some(d.device_id.clone()))
        .ok_or(())
}

/// The cable endpoint to render the mix into: the saved one if it is still a
/// real cable endpoint, otherwise whichever cable is detected. Anything else
/// (a stale id, a removed device, a non-cable device) is replaced.
fn choose_cable(saved: Option<&str>, devs: &[DeviceInfo]) -> Option<DeviceInfo> {
    let saved_ok = saved.and_then(|id| devs.iter().find(|d| d.device_id == id && devices::is_cable_input(d)));
    saved_ok.or_else(|| devs.iter().find(|d| devices::is_cable_input(d))).cloned()
}

fn choose_monitor(saved: Option<&str>, devs: &[DeviceInfo]) -> Option<String> {
    saved
        .filter(|id| {
            devs.iter().any(|d| {
                d.kind == "audiooutput" && d.device_id == *id && !devices::is_cable_render_label(&d.label)
            })
        })
        .map(str::to_string)
}

/// Detect the cable and (re)open whatever device streams are missing or
/// stale. Idempotent and cheap when nothing changed.
pub fn refresh_audio(app: &AppHandle) {
    let st = state(app);
    let _serial = st.audio_refresh.lock();
    let settings = st.settings.lock().clone();
    let devs = devices::list_devices();

    let cable = choose_cable(settings.output_device_id.as_deref(), &devs);
    let cable_id = cable.as_ref().map(|d| d.device_id.clone());
    let monitor = choose_monitor(settings.monitor_device_id.as_deref(), &devs);
    let live = st.engine.ensure_outputs(cable_id.clone(), monitor);

    let default_in = devices::default_device_id(wasapi::Direction::Capture);
    let comms_in = devices::default_communications_id(wasapi::Direction::Capture);
    match choose_input(
        settings.input_device_id.as_deref(),
        default_in.as_deref(),
        comms_in.as_deref(),
        &devs,
    ) {
        Ok(want) => {
            if let Err(e) = st.engine.ensure_input(want) {
                eprintln!("[audio] microphone unavailable: {e}");
            }
        }
        Err(()) => eprintln!("[audio] the only microphone is the virtual cable itself; mic left closed"),
    }
    let label = |id: &Option<String>| {
        id.as_ref()
            .and_then(|id| devs.iter().find(|d| &d.device_id == id))
            .map(|d| d.label.as_str())
            .unwrap_or("none")
            .to_string()
    };
    eprintln!(
        "[audio] mic: {} (default: {}) | cable: {} | live: {live}",
        label(&st.engine.input_device_id()),
        label(&default_in),
        label(&cable_id),
    );

    let status = RouterStatus {
        installed: cable.is_some(),
        output_device_id: cable_id.clone(),
        output_label: cable.as_ref().map(|d| d.label.clone()),
        mic_label: MIC_LABEL.to_string(),
        live,
    };
    let changed = {
        let mut guard = st.router.lock();
        let changed = *guard != status;
        *guard = status.clone();
        changed
    };
    if changed {
        let _ = app.emit("router:changed", &status);
    }

    // Persist a healed / newly detected cable id.
    if live && cable_id.is_some() && settings.output_device_id != cable_id {
        let next = {
            let mut guard = st.settings.lock();
            guard.output_device_id = cable_id;
            guard.clone()
        };
        save_settings(&st.data_dir, &next);
        let _ = app.emit("settings:changed", &next);
    }
    drop(_serial);
    sync_loopback(app);
}

/// Loopback capture runs while Audio Sharing is on OR Live Capture is armed on
/// computer audio — one stream serves both. Whether it reaches the call is a
/// separate switch in the mixer (`set_shared_to_mic`).
pub fn sync_loopback(app: &AppHandle) {
    let st = state(app);
    let settings = st.settings.lock().clone();
    let capture_wants = st.engine.mixer().capture_source() == Some(CaptureSource::Shared);
    let wanted = settings.share.enabled || capture_wants;
    let target = match (settings.share.mode.as_str(), settings.share.pid) {
        ("process", Some(pid)) => LoopbackTarget::Process(pid),
        _ => LoopbackTarget::System,
    };
    let result = st.engine.set_loopback(wanted.then_some(target));
    let status = LoopbackStatus {
        running: wanted && result.is_ok() && st.engine.loopback_running(),
        available: true,
        mode: wanted.then(|| settings.share.mode.clone()),
        pid: if wanted { settings.share.pid } else { None },
        error: result.err(),
    };
    set_loopback_status(app, status);
}

fn set_loopback_status(app: &AppHandle, status: LoopbackStatus) {
    let st = state(app);
    let changed = {
        let mut guard = st.loopback.lock();
        let changed = *guard != status;
        *guard = status.clone();
        changed
    };
    if changed {
        let _ = app.emit("loopback:status", &status);
    }
}

// ── Pads & capture actions (shared by UI commands and global hotkeys) ────────

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hold {
    Down,
    Up,
}

pub fn trigger_pad(app: &AppHandle, sound: &Sound, hold: Option<Hold>) -> Result<(), String> {
    let st = state(app);
    let mode = PlayMode::parse(&sound.mode);
    if mode == PlayMode::Hold {
        match hold {
            Some(Hold::Up) => {
                st.engine.stop_clip(&sound.id);
                return Ok(());
            }
            // No press/release information: behave as a toggle.
            None if st.engine.is_playing(&sound.id) => {
                st.engine.stop_clip(&sound.id);
                return Ok(());
            }
            _ => {}
        }
    }
    let data = st
        .engine
        .load(&sound.id, &st.library.sound_path(sound))
        .map_err(|e| format!("Couldn't play “{}”: {e}", sound.name))?;
    st.engine.play_clip(
        &sound.id,
        data,
        sound.volume,
        mode,
        (sound.trim_start_sec, sound.trim_end_sec),
    );
    Ok(())
}

/// Start (or restart with new settings) the rolling capture buffer.
pub fn arm_capture(app: &AppHandle) {
    let st = state(app);
    let capture = st.settings.lock().capture.clone();
    let source = if capture.source == "mic" { CaptureSource::Mic } else { CaptureSource::Shared };
    st.engine.arm_capture(source, capture.rolling_seconds.clamp(5, 300));
}

fn offer_clip(app: &AppHandle, clip: Option<Vec<f32>>) {
    let Some(clip) = clip.filter(|c| !c.is_empty()) else { return };
    *state(app).pending_clip.lock() = Some(clip);
    let _ = app.emit("capture:pending", ());
    // Grabbed by hotkey while closed to the tray: bring the window up so the
    // clip can be trimmed and saved (it picks up the pending clip on load).
    show_window(app);
}

pub fn clip_that(app: &AppHandle) {
    let st = state(app);
    let seconds = st.settings.lock().capture.clip_seconds;
    offer_clip(app, st.engine.clip_that(seconds));
}

pub fn toggle_record(app: &AppHandle) {
    let st = state(app);
    if st.engine.mixer().is_recording() {
        let clip = st.engine.stop_record();
        *st.record_started.lock() = None;
        offer_clip(app, clip);
    } else if st.engine.start_record() {
        *st.record_started.lock() = Some(now_ms());
    }
    let _ = app.emit("capture:state", ());
}

// ── Global hotkeys ──────────────────────────────────────────────────────────

/// (Re)register every pad hotkey and the capture hotkeys. Unlike a browser
/// shell, the OS reports both press and release, so hold-to-play pads work
/// from global hotkeys too.
pub fn register_hotkeys(app: &AppHandle) {
    let st = state(app);
    let shortcuts = app.global_shortcut();
    let _ = shortcuts.unregister_all();
    let mut map = st.hotkeys.lock();
    map.clear();

    let mut wanted: Vec<(String, String)> = Vec::new();
    for sound in st.library.get().sounds {
        if let Some(hk) = sound.hotkey.filter(|h| !h.is_empty()) {
            wanted.push((hk, format!("pad:{}", sound.id)));
        }
    }
    let hk = st.settings.lock().hotkeys.clone();
    if let Some(h) = hk.clip_that.filter(|h| !h.is_empty()) {
        wanted.push((h, "capture:clipThat".to_string()));
    }
    if let Some(h) = hk.record_toggle.filter(|h| !h.is_empty()) {
        wanted.push((h, "capture:recordToggle".to_string()));
    }
    if let Some(h) = hk.voice_toggle.filter(|h| !h.is_empty()) {
        wanted.push((h, "voice:toggle".to_string()));
    }
    if let Some(h) = hk.autotune_toggle.filter(|h| !h.is_empty()) {
        wanted.push((h, "autotune:toggle".to_string()));
    }
    for (h, id) in st.voices.hotkeys() {
        wanted.push((h, format!("voice:id:{id}")));
    }

    let mut failed: Vec<String> = Vec::new();
    for (accelerator, action) in wanted {
        let Ok(shortcut) = Shortcut::from_str(&accelerator) else {
            eprintln!("[hotkeys] unsupported hotkey {accelerator}");
            failed.push(accelerator);
            continue;
        };
        if map.contains_key(&shortcut.id()) {
            continue; // first binding wins when two pads share a combo
        }
        match shortcuts.register(shortcut) {
            Ok(()) => {
                map.insert(shortcut.id(), action);
            }
            // Usually: another program already owns the combination.
            Err(e) => {
                eprintln!("[hotkeys] could not register {accelerator}: {e}");
                failed.push(accelerator);
            }
        }
    }
    drop(map);
    if !failed.is_empty() {
        let list = failed.join(", ").replace("Control", "Ctrl");
        let _ = app.emit(
            "app:notice",
            format!("Hotkey unavailable (in use by another program?): {list}"),
        );
    }
}

pub fn on_shortcut(app: &AppHandle, shortcut: &Shortcut, key_state: ShortcutState) {
    let Some(action) = state(app).hotkeys.lock().get(&shortcut.id()).cloned() else { return };
    let app = app.clone();
    // Off the event loop: the first play of a sound decodes its file.
    std::thread::spawn(move || {
        let pressed = key_state == ShortcutState::Pressed;
        if let Some(id) = action.strip_prefix("pad:") {
            let Some(sound) = state(&app).library.sound(id) else { return };
            let hold = if pressed { Hold::Down } else { Hold::Up };
            if sound.mode == "hold" {
                if let Err(e) = trigger_pad(&app, &sound, Some(hold)) {
                    eprintln!("[hotkeys] {e}");
                }
            } else if pressed {
                if let Err(e) = trigger_pad(&app, &sound, None) {
                    eprintln!("[hotkeys] {e}");
                }
            }
        } else if pressed && action == "capture:clipThat" {
            clip_that(&app);
        } else if pressed && action == "capture:recordToggle" {
            toggle_record(&app);
        } else if pressed && action == "voice:toggle" {
            voice_hotkey(&app, None);
        } else if pressed && action == "autotune:toggle" {
            let on = state(&app).settings.lock().autotune.enabled;
            apply_settings(&app, &serde_json::json!({ "autotune": { "enabled": !on } }));
        } else if let Some(id) = action.strip_prefix("voice:id:").filter(|_| pressed) {
            voice_hotkey(&app, Some(id));
        }
    });
}

// ── Opened files ────────────────────────────────────────────────────────────

/// Import the sound packs named on a command line: PatchBay was started by
/// opening a `.pbsounds` file, or one was opened while it was running.
pub fn open_packs(app: &AppHandle, args: &[String]) {
    let paths: Vec<PathBuf> =
        args.iter().map(PathBuf::from).filter(|p| packs::is_pack(p) && p.is_file()).collect();
    if paths.is_empty() {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = state(&app);
        for path in paths {
            let folder = st.library.get().folders.first().cloned().unwrap_or_else(|| "General".to_string());
            match st.library.import_pack(&st.tools, &path, &folder).await {
                Ok((lib, _)) => {
                    let _ = app.emit("library:changed", &lib);
                }
                Err(e) => {
                    let _ = app.emit("app:notice", e);
                }
            }
        }
    });
}

// ── Window & tray ───────────────────────────────────────────────────────────

pub fn show_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    let app = app.clone();
    // WebView2 deadlocks if a window is created from inside an event handler
    // on Windows, so build it from another thread.
    std::thread::spawn(move || {
        if app.get_webview_window("main").is_some() {
            return;
        }
        let built = WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
            .title("PatchBay")
            .inner_size(1180.0, 780.0)
            .min_inner_size(940.0, 620.0)
            .background_color(tauri::window::Color(12, 13, 16, 255))
            .build();
        match built {
            Ok(_) => state(&app).window_open.store(true, Ordering::SeqCst),
            Err(e) => eprintln!("[window] could not open the window: {e}"),
        }
    });
}

pub fn quit(app: &AppHandle) {
    state(app).quitting.store(true, Ordering::SeqCst);
    app.exit(0);
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let st = state(app);
    let open = MenuItem::with_id(app, "open", "Open PatchBay", true, None::<&str>)?;
    let startup = CheckMenuItem::with_id(
        app,
        "startup",
        "Start with Windows",
        true,
        st.settings.lock().launch_on_startup,
        None::<&str>,
    )?;
    let updates = MenuItem::with_id(app, "updates", "Check for updates", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit PatchBay", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &open,
            &PredefinedMenuItem::separator(app)?,
            &startup,
            &updates,
            &PredefinedMenuItem::separator(app)?,
            &quit_item,
        ],
    )?;
    *st.tray_startup_item.lock() = Some(startup);

    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("PatchBay — soundboard & virtual microphone")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_window(app),
            "startup" => {
                let checked = state(app)
                    .tray_startup_item
                    .lock()
                    .as_ref()
                    .and_then(|i| i.is_checked().ok())
                    .unwrap_or(false);
                apply_settings(app, &serde_json::json!({ "launchOnStartup": checked }));
            }
            "updates" => {
                show_window(app);
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = crate::updater::check(&app, true).await;
                });
            }
            "quit" => quit(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

pub fn on_window_event(window: &tauri::Window, event: &WindowEvent) {
    if window.label() != "main" {
        return;
    }
    let app = window.app_handle();
    let st = state(app);
    match event {
        WindowEvent::CloseRequested { .. } => {
            let to_tray = st.settings.lock().close_to_tray && !st.quitting.load(Ordering::SeqCst);
            if to_tray && !st.tray_hint_shown.swap(true, Ordering::SeqCst) {
                let _ = app
                    .notification()
                    .builder()
                    .title("PatchBay is still running")
                    .body("Your virtual mic and hotkeys stay active. Right-click the tray icon to quit.")
                    .show();
            }
            // The window is allowed to close either way; `on_run_event`
            // decides whether the app outlives it.
        }
        WindowEvent::Destroyed => {
            st.window_open.store(false, Ordering::SeqCst);
            st.spectrum_on.store(false, Ordering::SeqCst);
            // "Test mic" restores itself from the UI; make sure a window
            // closed mid-test cannot leave hear-myself stuck on.
            // Likewise a voice left auditioning in the editor.
            let auditioning = st.voice_preview.lock().take().is_some();
            if st.monitor_override.swap(false, Ordering::SeqCst) || auditioning {
                let settings = st.settings.lock().clone();
                apply_engine_params(&st, &settings);
            }
            st.engine.release_idle_buffers();
        }
        _ => {}
    }
}

pub fn on_run_event(app: &AppHandle, event: RunEvent) {
    match event {
        // Fired when the last window closes. With close-to-tray on, keep the
        // process (and the virtual mic) alive; an explicit quit passes a code.
        RunEvent::ExitRequested { api, code, .. } => {
            let st = state(app);
            if code.is_none()
                && !st.quitting.load(Ordering::SeqCst)
                && st.settings.lock().close_to_tray
            {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            let _ = app.global_shortcut().unregister_all();
        }
        _ => {}
    }
}

// ── Background workers ──────────────────────────────────────────────────────

#[derive(Serialize, Clone)]
struct MeterFrame {
    mic: f32,
    master: f32,
    shared: f32,
    capture: f32,
    tuning: Option<Reading>,
    #[serde(skip_serializing_if = "Option::is_none")]
    spectrum: Option<Vec<u8>>,
}

fn spawn_workers(
    app: &AppHandle,
    stream_events: Receiver<StreamEvent>,
    clips_changed: Receiver<()>,
    devices_tx: Sender<()>,
    devices_rx: Receiver<()>,
) {
    // Streams that died on their own (device unplugged, driver reset).
    let handle = app.clone();
    std::thread::spawn(move || {
        while let Ok(event) = stream_events.recv() {
            let StreamEvent::Ended { kind, error } = event;
            eprintln!("[audio] {kind:?} stream ended: {error}");
            if kind == StreamKind::Loopback {
                // The shared program probably exited. Report it; retrying on
                // our own would just loop.
                let mut status = state(&handle).loopback.lock().clone();
                status.running = false;
                status.error = Some(error);
                set_loopback_status(&handle, status);
                continue;
            }
            // Let Windows finish rearranging devices, fold bursts into one pass.
            std::thread::sleep(Duration::from_millis(400));
            while stream_events.try_recv().is_ok() {}
            refresh_audio(&handle);
            std::thread::sleep(Duration::from_millis(1500));
        }
    });

    // Device plugged / unplugged / default changed.
    std::thread::spawn(move || {
        devices::init_com();
        let Ok(enumerator) = wasapi::DeviceEnumerator::new() else { return };
        let mut callbacks = wasapi::DeviceEventCallbacks::new();
        let tx = devices_tx.clone();
        callbacks.set_device_added_callback(move |_| {
            let _ = tx.send(());
        });
        let tx = devices_tx.clone();
        callbacks.set_device_removed_callback(move |_| {
            let _ = tx.send(());
        });
        let tx = devices_tx.clone();
        callbacks.set_device_state_callback(move |_, _| {
            let _ = tx.send(());
        });
        let tx = devices_tx.clone();
        callbacks.set_default_device_callback(move |_, _, _| {
            let _ = tx.send(());
        });
        // Notifications stop when the registration is dropped: park forever.
        let _registration = enumerator.register_notification_callback(callbacks);
        loop {
            std::thread::park();
        }
    });
    let handle = app.clone();
    std::thread::spawn(move || {
        while devices_rx.recv().is_ok() {
            std::thread::sleep(Duration::from_millis(500));
            while devices_rx.try_recv().is_ok() {}
            refresh_audio(&handle);
            let _ = handle.emit("devices:changed", ());
        }
    });

    // The set of playing clips changed.
    let handle = app.clone();
    std::thread::spawn(move || {
        while clips_changed.recv().is_ok() {
            while clips_changed.try_recv().is_ok() {}
            let _ = handle.emit("clips:changed", state(&handle).engine.active_keys());
        }
    });

    // Meters, ~30 fps, only while a window exists to draw them.
    let handle = app.clone();
    std::thread::spawn(move || loop {
        let st = state(&handle);
        if !st.window_open.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(250));
            continue;
        }
        let levels = st.engine.take_levels();
        let spectrum = st.spectrum_on.load(Ordering::SeqCst).then(|| st.engine.spectrum_bars());
        let _ = handle.emit(
            "meters",
            MeterFrame {
                mic: levels.mic,
                master: levels.master,
                shared: levels.shared,
                capture: levels.capture,
                tuning: levels.tuning,
                spectrum,
            },
        );
        std::thread::sleep(Duration::from_millis(33));
    });
}

// ── Startup ─────────────────────────────────────────────────────────────────

pub fn setup(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    // PATCHBAY_DATA_DIR runs a throwaway profile (development and testing)
    // without touching the real library or settings.
    let data_dir = match std::env::var_os("PATCHBAY_DATA_DIR") {
        Some(dir) => PathBuf::from(dir),
        None => {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            migrate_from_electron(&dir);
            dir
        }
    };
    std::fs::create_dir_all(&data_dir)?;
    let resource_dir = app.path().resource_dir().ok();

    let http = reqwest::Client::builder()
        .user_agent(concat!("PatchBay/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .build()?;

    let (stream_tx, stream_rx) = channel();
    let (clips_tx, clips_rx) = channel();
    let (devices_tx, devices_rx) = channel();

    let settings = load_settings(&data_dir);
    let st = AppState {
        library: LibraryStore::load(&data_dir),
        voices: VoiceStore::load(&data_dir),
        voice_preview: Mutex::new(None),
        tools: Tools::new(resource_dir.clone(), &data_dir, http.clone()),
        engine: Engine::new(stream_tx, clips_tx),
        settings: Mutex::new(settings.clone()),
        http,
        data_dir,
        resource_dir,
        router: Mutex::new(RouterStatus { mic_label: MIC_LABEL.to_string(), ..Default::default() }),
        loopback: Mutex::new(LoopbackStatus::default()),
        pending_clip: Mutex::new(None),
        record_started: Mutex::new(None),
        hotkeys: Mutex::new(HashMap::new()),
        audio_refresh: Mutex::new(()),
        monitor_override: AtomicBool::new(false),
        spectrum_on: AtomicBool::new(false),
        window_open: AtomicBool::new(false),
        quitting: AtomicBool::new(false),
        tray_hint_shown: AtomicBool::new(false),
        tray_startup_item: Mutex::new(None),
        update_info: Mutex::new(None),
        pending_update: tokio::sync::Mutex::new(None),
    };
    apply_engine_params(&st, &settings);
    app.manage(st);

    build_tray(app)?;
    register_hotkeys(app);
    spawn_workers(app, stream_rx, clips_rx, devices_tx, devices_rx);

    // Windows startup launches us with --hidden: straight to the tray.
    if !std::env::args().any(|a| a == "--hidden") {
        show_window(app);
    }

    // Started by opening a sound pack: add its sounds.
    open_packs(app, &std::env::args().skip(1).collect::<Vec<_>>());

    // Opening devices can take a moment; don't hold the window up for it.
    let handle = app.clone();
    std::thread::spawn(move || refresh_audio(&handle));

    // Keep the startup entry pointing at the current executable.
    if settings.launch_on_startup && !cfg!(debug_assertions) {
        sync_autostart(app, true);
    }

    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let st = state(&handle);
        // Fetch any missing external tools in the background.
        st.tools.ensure_deps(&handle).await;
        // Heal sounds imported while still Voicemod-obfuscated (they play as silence).
        let fixed = st.library.repair_obfuscated(&st.tools).await;
        if !fixed.is_empty() {
            for id in &fixed {
                st.engine.invalidate(id);
            }
            let _ = handle.emit("library:changed", st.library.get());
        }
    });

    if settings.auto_check_updates && !cfg!(debug_assertions) {
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(Duration::from_secs(8)).await;
            let _ = crate::updater::check(&handle, false).await;
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, label: &str, kind: &str) -> DeviceInfo {
        DeviceInfo { device_id: id.into(), label: label.into(), kind: kind.into() }
    }

    fn rig() -> Vec<DeviceInfo> {
        vec![
            dev("mic", "Microphone (HyperX Cloud III)", "audioinput"),
            dev("cable-out", "CABLE Output (VB-Audio Virtual Cable)", "audioinput"),
            dev("phones", "Headphones (HyperX Cloud III)", "audiooutput"),
            dev("cable-in", "CABLE Input (VB-Audio Virtual Cable)", "audiooutput"),
            dev("cable-16", "CABLE In 16ch (VB-Audio Virtual Cable)", "audiooutput"),
        ]
    }

    #[test]
    fn electron_data_is_copied_once_and_device_ids_are_reset() {
        let root = std::env::temp_dir().join(format!("pb-mig-{}", uuid::Uuid::new_v4()));
        let (old, new) = (root.join("old"), root.join("new"));
        std::fs::create_dir_all(old.join("sounds")).unwrap();
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(old.join("sounds").join("a.wav"), b"RIFFdata").unwrap();
        std::fs::write(old.join("library.json"), r#"{"folders":["General"],"sounds":[]}"#).unwrap();
        std::fs::write(
            old.join("config.json"),
            r#"{"theme":"light","micGain":1.4,"inputDeviceId":"chromium-hash","outputDeviceId":"x","setupComplete":true}"#,
        )
        .unwrap();

        migrate_from(&old, &new);
        assert!(new.join("sounds").join("a.wav").is_file());
        assert!(new.join("library.json").is_file());
        let s = load_settings(&new);
        assert_eq!((s.theme.as_str(), s.mic_gain, s.setup_complete), ("light", 1.4, true));
        assert_eq!(
            (s.input_device_id.clone(), s.output_device_id.clone()),
            (None, None),
            "browser ids are dropped"
        );

        // A second run must not clobber what the user has done since.
        let mut changed = s.clone();
        changed.theme = "dark".into();
        save_settings(&new, &changed);
        migrate_from(&old, &new);
        assert_eq!(load_settings(&new).theme, "dark");
        assert!(old.join("config.json").is_file(), "the old install is left untouched");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn cable_target_is_healed_to_the_real_cable_endpoint() {
        let devs = rig();
        assert_eq!(choose_cable(None, &devs).unwrap().device_id, "cable-in");
        // A stale id, the old "default" alias, or a real output must never be used.
        assert_eq!(choose_cable(Some("default"), &devs).unwrap().device_id, "cable-in");
        assert_eq!(choose_cable(Some("phones"), &devs).unwrap().device_id, "cable-in");
        assert_eq!(choose_cable(Some("cable-in"), &devs).unwrap().device_id, "cable-in");
        let no_cable: Vec<DeviceInfo> = devs.into_iter().filter(|d| !d.label.contains("CABLE")).collect();
        assert!(choose_cable(Some("phones"), &no_cable).is_none(), "no cable → mix goes nowhere");
    }

    #[test]
    fn mic_is_never_the_virtual_cable_itself() {
        let devs = rig();
        assert_eq!(choose_input(Some("mic"), Some("mic"), None, &devs), Ok(Some("mic".into())));
        assert_eq!(choose_input(None, Some("mic"), None, &devs), Ok(None), "plain default");
        assert_eq!(choose_input(Some("gone"), Some("mic"), None, &devs), Ok(None), "unplugged → default");
        // Cable output set as the Windows default mic: pick a real mic instead.
        assert_eq!(choose_input(None, Some("cable-out"), None, &devs), Ok(Some("mic".into())));
        assert_eq!(
            choose_input(Some("cable-out"), Some("cable-out"), None, &devs),
            Ok(Some("mic".into()))
        );
        let only_cable = vec![dev("cable-out", "CABLE Output (VB-Audio Virtual Cable)", "audioinput")];
        assert_eq!(choose_input(None, Some("cable-out"), None, &only_cable), Err(()));
    }

    #[test]
    fn fallback_mic_skips_silent_virtual_devices() {
        // The order Windows really lists them in on a machine with Steam installed.
        let devs = vec![
            dev("steam", "Microphone (Steam Streaming Microphone)", "audioinput"),
            dev("cable-out", "CABLE Output (VB-Audio Virtual Cable)", "audioinput"),
            dev("usb", "Microphone (USB Audio Device)", "audioinput"),
            dev("hyperx", "Microphone (HyperX Cloud III)", "audioinput"),
        ];
        assert_eq!(choose_input(None, Some("cable-out"), None, &devs), Ok(Some("usb".into())));
        // The communications default wins when it is a real microphone…
        assert_eq!(
            choose_input(None, Some("cable-out"), Some("hyperx"), &devs),
            Ok(Some("hyperx".into()))
        );
        // …but not when it is the cable or another virtual device.
        assert_eq!(
            choose_input(None, Some("cable-out"), Some("cable-out"), &devs),
            Ok(Some("usb".into()))
        );
        assert_eq!(choose_input(None, Some("cable-out"), Some("steam"), &devs), Ok(Some("usb".into())));
        // A virtual mic the user picked by hand is respected.
        assert_eq!(choose_input(Some("steam"), Some("cable-out"), None, &devs), Ok(Some("steam".into())));
        // Only virtual devices besides the cable: better than nothing.
        assert_eq!(choose_input(None, Some("cable-out"), None, &devs[..2]), Ok(Some("steam".into())));
    }

    #[test]
    fn monitor_never_targets_a_cable_endpoint() {
        let devs = rig();
        assert_eq!(choose_monitor(Some("phones"), &devs), Some("phones".into()));
        assert_eq!(choose_monitor(Some("cable-in"), &devs), None);
        assert_eq!(choose_monitor(Some("cable-16"), &devs), None);
        assert_eq!(choose_monitor(Some("gone"), &devs), None);
        assert_eq!(choose_monitor(None, &devs), None);
    }
}
