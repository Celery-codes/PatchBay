//! Data shared with the UI. Field names serialise in camelCase to match
//! `src/shared/types.ts`, and the on-disk JSON is the same shape the Electron
//! version wrote, so an existing library and config carry straight over.

use serde::{Deserialize, Serialize};

use crate::audio::autotune::Autotune;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sound {
    pub id: String,
    pub name: String,
    /// File name inside the data directory's `sounds` folder.
    pub file: String,
    pub folder: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub hotkey: Option<String>,
    #[serde(default = "one")]
    pub volume: f32,
    #[serde(default = "oneshot")]
    pub mode: String,
    #[serde(default)]
    pub duration_sec: Option<f64>,
    /// Non-destructive crop, seconds into the file.
    #[serde(default)]
    pub trim_start_sec: Option<f64>,
    #[serde(default)]
    pub trim_end_sec: Option<f64>,
    /// "import" | "url" | "capture"
    #[serde(default = "import")]
    pub source: String,
    /// Where the sound came from (path or URL), used to dedupe re-imports.
    #[serde(default)]
    pub origin_path: Option<String>,
    #[serde(default)]
    pub created_at: f64,
}

fn one() -> f32 {
    1.0
}
fn oneshot() -> String {
    "oneshot".to_string()
}
fn import() -> String {
    "import".to_string()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Library {
    pub folders: Vec<String>,
    pub sounds: Vec<Sound>,
}

impl Default for Library {
    fn default() -> Self {
        Self { folders: vec!["General".to_string()], sounds: Vec::new() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ShareSettings {
    pub enabled: bool,
    /// "system" | "process"
    pub mode: String,
    pub pid: Option<u32>,
    pub process_name: Option<String>,
}

impl Default for ShareSettings {
    fn default() -> Self {
        Self { enabled: false, mode: "system".to_string(), pid: None, process_name: None }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CaptureSettings {
    /// "shared" | "mic"
    pub source: String,
    pub rolling_seconds: u32,
    pub clip_seconds: u32,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self { source: "shared".to_string(), rolling_seconds: 30, clip_seconds: 10 }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct VoiceSettings {
    pub enabled: bool,
    /// Id of the selected voice, built-in or custom (see `voices::VoiceStore`).
    pub voice_id: String,
}

impl Default for VoiceSettings {
    fn default() -> Self {
        Self { enabled: false, voice_id: "deep".to_string() }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct HotkeySettings {
    pub clip_that: Option<String>,
    pub record_toggle: Option<String>,
    /// Turns the voice changer on and off.
    pub voice_toggle: Option<String>,
    /// Turns autotune on and off.
    pub autotune_toggle: Option<String>,
}

impl Default for HotkeySettings {
    fn default() -> Self {
        Self {
            clip_that: Some("Control+Shift+C".to_string()),
            record_toggle: Some("Control+Shift+R".to_string()),
            voice_toggle: None,
            autotune_toggle: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub theme: String,
    pub accent: String,
    pub pad_size: String,

    pub input_device_id: Option<String>,
    /// Playback endpoint the mix is rendered into (CABLE Input).
    pub output_device_id: Option<String>,
    /// Real output used for local monitoring, never the virtual cable.
    pub monitor_device_id: Option<String>,

    pub mic_gain: f32,
    pub clip_gain: f32,
    pub shared_gain: f32,
    pub master_gain: f32,

    pub gate_enabled: bool,
    pub gate_threshold_db: f32,
    pub noise_suppression: bool,
    pub monitor_enabled: bool,
    /// Voice changer, on the mic path only.
    pub voice: VoiceSettings,
    /// Pitch correction for the mic, over whatever voice is on (or none).
    pub autotune: Autotune,

    pub soundboard_to_mic: bool,
    pub preview_volume: f32,

    pub share: ShareSettings,
    pub capture: CaptureSettings,
    pub hotkeys: HotkeySettings,

    pub router_kind: String,
    pub setup_complete: bool,

    pub launch_on_startup: bool,
    pub close_to_tray: bool,
    /// Look for a new version on startup and offer it in the app.
    pub auto_check_updates: bool,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            accent: "#5b8def".to_string(),
            pad_size: "md".to_string(),
            input_device_id: None,
            output_device_id: None,
            monitor_device_id: None,
            mic_gain: 1.0,
            clip_gain: 0.9,
            shared_gain: 0.5,
            master_gain: 1.0,
            gate_enabled: true,
            gate_threshold_db: -50.0,
            noise_suppression: true,
            monitor_enabled: false,
            voice: VoiceSettings::default(),
            autotune: Autotune::default(),
            soundboard_to_mic: true,
            preview_volume: 1.0,
            share: ShareSettings::default(),
            capture: CaptureSettings::default(),
            hotkeys: HotkeySettings::default(),
            router_kind: "vbcable".to_string(),
            setup_complete: false,
            launch_on_startup: false,
            close_to_tray: true,
            auto_check_updates: true,
        }
    }
}

/// State of the loopback (system / per-app audio) capture. Named for the
/// helper process the Electron version used; capture is built in now, so
/// `available` is always true.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct LoopbackStatus {
    pub running: bool,
    pub available: bool,
    pub mode: Option<String>,
    pub pid: Option<u32>,
    pub error: Option<String>,
}

impl Default for LoopbackStatus {
    fn default() -> Self {
        Self { running: false, available: true, mode: None, pid: None, error: None }
    }
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RouterStatus {
    pub installed: bool,
    pub output_device_id: Option<String>,
    pub output_label: Option<String>,
    /// What users must pick as their microphone in Discord / Zoom / OBS.
    pub mic_label: String,
    /// The mix is actually being rendered into the cable right now.
    pub live: bool,
}

#[derive(Serialize, Clone, Debug, Default)]
pub struct ToolStatus {
    pub ffmpeg: Option<String>,
    pub ffprobe: Option<String>,
    pub ytdlp: Option<String>,
    pub deno: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
pub struct DepsProgress {
    /// "ffmpeg" | "yt-dlp" | "deno" | "all"
    pub tool: String,
    /// "downloading" | "installing" | "done" | "error"
    pub phase: String,
    pub percent: Option<f64>,
    pub error: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CommunitySound {
    pub id: String,
    pub title: String,
    pub author: String,
    pub category: String,
    pub tags: Vec<String>,
    pub mp3_url: String,
    pub thumbnail_url: Option<String>,
    pub duration_ms: Option<f64>,
    pub downloads: u64,
    pub likes: u64,
    pub explicit: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CommunityPage {
    pub total: u64,
    pub page: u32,
    pub last_page: u32,
    pub items: Vec<CommunitySound>,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
}

/// Deep-merge a JSON patch into the current settings, the way the UI sends
/// partial updates (`{ share: { enabled: true } }` must not wipe the rest of
/// `share`). Unknown keys are ignored; a patch that would make the settings
/// invalid is rejected and the current settings are returned unchanged.
pub fn merge_settings(current: &AppSettings, patch: &serde_json::Value) -> AppSettings {
    fn merge(base: &mut serde_json::Value, patch: &serde_json::Value) {
        match (base, patch) {
            (serde_json::Value::Object(b), serde_json::Value::Object(p)) => {
                for (k, v) in p {
                    match b.get_mut(k) {
                        Some(existing) if existing.is_object() && v.is_object() => merge(existing, v),
                        _ => {
                            b.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
            (b, p) => *b = p.clone(),
        }
    }
    let Ok(mut value) = serde_json::to_value(current) else {
        return current.clone();
    };
    merge(&mut value, patch);
    serde_json::from_value(value).unwrap_or_else(|_| current.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn partial_nested_patch_keeps_sibling_fields() {
        let mut s = AppSettings::default();
        s.share.pid = Some(42);
        let next = merge_settings(&s, &json!({ "share": { "enabled": true }, "micGain": 1.3 }));
        assert!(next.share.enabled);
        assert_eq!(next.share.pid, Some(42));
        assert_eq!(next.mic_gain, 1.3);
        assert_eq!(next.theme, "dark");
    }

    #[test]
    fn null_clears_an_optional_and_bad_patch_is_rejected() {
        let mut s = AppSettings::default();
        s.input_device_id = Some("abc".into());
        let next = merge_settings(&s, &json!({ "inputDeviceId": null }));
        assert_eq!(next.input_device_id, None);
        let same = merge_settings(&s, &json!({ "micGain": "loud" }));
        assert_eq!(same, s);
    }

    #[test]
    fn electron_config_and_library_files_load() {
        // Shape written by the Electron app, including a key this version dropped
        // and missing keys this version added.
        let cfg = json!({
            "theme": "light", "accent": "#7c6ff0", "padSize": "lg",
            "inputDeviceId": "a1b2", "outputDeviceId": "default", "monitorDeviceId": null,
            "micGain": 1.3, "clipGain": 0.9, "sharedGain": 0.5, "masterGain": 1,
            "gateEnabled": true, "gateThresholdDb": -50, "monitorEnabled": false,
            "share": { "enabled": false, "mode": "system", "pid": null, "processName": null },
            "capture": { "source": "shared", "rollingSeconds": 30, "clipSeconds": 10 },
            "hotkeys": { "clipThat": "Control+Shift+C", "recordToggle": null },
            "routerKind": "vbcable", "setupComplete": true, "someOldKey": 1
        });
        let s: AppSettings = serde_json::from_value(cfg).unwrap();
        assert_eq!(s.theme, "light");
        assert_eq!(s.hotkeys.record_toggle, None);
        assert!(s.noise_suppression, "missing keys take defaults");
        assert!(!s.voice.enabled, "the voice changer is off until asked for");
        assert!(!s.autotune.enabled, "so is autotune");
        assert!(s.close_to_tray);

        let lib = json!({
            "folders": ["General"],
            "sounds": [{
                "id": "1", "name": "Airhorn", "file": "1.wav", "folder": "General",
                "color": null, "icon": null, "hotkey": "Control+1", "volume": 0.8,
                "mode": "hold", "durationSec": null, "source": "import",
                "originPath": "C:\\a.mp3", "createdAt": 1718000000000u64
            }]
        });
        let l: Library = serde_json::from_value(lib).unwrap();
        assert_eq!(l.sounds[0].mode, "hold");
        assert_eq!(l.sounds[0].trim_start_sec, None);
    }
}
