//! Everything the UI can ask for. Thin wrappers: the behaviour lives in
//! `app`, `library`, `audio` and friends.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Emitter};
use tauri_plugin_dialog::DialogExt;

use crate::app::{self, state, Hold};
use crate::audio::decode;
use crate::audio::devices::{self, DeviceInfo, ProcessInfo};
use crate::audio::voice::VoiceParams;
use crate::audio::PlayMode;
use crate::types::{
    AppSettings, CommunityPage, Library, LoopbackStatus, RouterStatus, ToolStatus, UpdateInfo,
};
use crate::voices::{self, VoiceInfo};
use crate::{clipboard, packs, tuna, updater, vbcable};

type Res<T> = Result<T, String>;

/// Run blocking work (file decode, device enumeration) off the async runtime.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Res<T> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())
}

/// After any library change: tell every listener and rebind pad hotkeys.
fn library_changed(app: &AppHandle, lib: &Library) {
    let _ = app.emit("library:changed", lib);
    app::register_hotkeys(app);
}

// ── Settings ────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn settings_get(app: AppHandle) -> AppSettings {
    state(&app).settings.lock().clone()
}

#[tauri::command]
pub async fn settings_update(app: AppHandle, patch: Value) -> Res<AppSettings> {
    blocking(move || app::apply_settings(&app, &patch)).await
}

// ── Library ─────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn library_get(app: AppHandle) -> Library {
    state(&app).library.get()
}

#[derive(Serialize)]
pub struct Imported {
    library: Library,
    /// Worth telling the user: what a sound pack added, or what went wrong
    /// with part of the import.
    notice: Option<String>,
}

/// Import audio files and `.pbsounds` packs. Fails only if nothing came in.
#[tauri::command]
pub async fn library_import_files(app: AppHandle, paths: Vec<String>, folder: String) -> Res<Imported> {
    let st = state(&app);
    let (pack_paths, audio): (Vec<String>, Vec<String>) =
        paths.into_iter().partition(|p| packs::is_pack(std::path::Path::new(p)));
    let (mut notes, mut errors, mut imported) = (Vec::new(), Vec::new(), false);
    for path in &pack_paths {
        match st.library.import_pack(&st.tools, std::path::Path::new(path), &folder).await {
            Ok((_, report)) => {
                imported = true;
                notes.push(report.summary());
            }
            Err(e) => errors.push(e),
        }
    }
    if !audio.is_empty() {
        match st.library.import_files(&st.tools, audio, &folder).await {
            Ok(_) => imported = true,
            Err(e) => errors.push(e),
        }
    }
    let library = st.library.get();
    library_changed(&app, &library);
    if !imported && !errors.is_empty() {
        return Err(errors.join("; "));
    }
    notes.extend(errors);
    Ok(Imported { library, notice: (!notes.is_empty()).then(|| notes.join(" ")) })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedPack {
    sounds: usize,
    bytes: u64,
    file_name: String,
}

/// Pack sounds into one `.pbsounds` file for a friend. `to` is "clipboard"
/// (the file is copied, ready to paste into a chat) or "file" (a save
/// dialog; resolves to None if it was cancelled).
#[tauri::command]
pub async fn library_share(
    app: AppHandle,
    ids: Vec<String>,
    name: String,
    keep_folders: bool,
    to: String,
) -> Res<Option<SharedPack>> {
    let file_name = packs::file_name(&name);
    let to_clipboard = to == "clipboard";
    let dest = if to_clipboard {
        // One staging folder, emptied each time: the file must outlive this
        // call (the clipboard only points at it) but must not pile up.
        let dir = std::env::temp_dir().join("PatchBay Share");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't prepare the file: {e}"))?;
        dir.join(&file_name)
    } else {
        let (app, file_name) = (app.clone(), file_name.clone());
        let picked = blocking(move || {
            app.dialog()
                .file()
                .set_title("Save sounds to share")
                .set_file_name(file_name)
                .add_filter("PatchBay sounds", &[packs::EXTENSION])
                .blocking_save_file()
                .and_then(|f| f.into_path().ok())
        })
        .await?;
        let Some(path) = picked else { return Ok(None) };
        path
    };
    let st = state(&app);
    let sounds = st.library.export_pack(&st.tools, &ids, &name, keep_folders, &dest).await?;
    if to_clipboard {
        let dest = dest.clone();
        blocking(move || clipboard::copy_file(&dest)).await??;
    }
    let bytes = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
    let file_name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(file_name);
    Ok(Some(SharedPack { sounds, bytes, file_name }))
}

#[tauri::command]
pub async fn library_import_url(app: AppHandle, url: String, folder: String) -> Res<Library> {
    let st = state(&app);
    let lib = st.library.import_url(&st.tools, &url, &folder).await?;
    library_changed(&app, &lib);
    Ok(lib)
}

/// Body: the WAV file. Headers: `x-name` / `x-folder` (URI-encoded), `x-duration`.
#[tauri::command]
pub fn library_add_capture(app: AppHandle, request: Request<'_>) -> Res<Library> {
    let InvokeBody::Raw(wav) = request.body() else {
        return Err("expected binary capture data".to_string());
    };
    let header = |name: &str| {
        request
            .headers()
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(|v| percent_decode(v))
            .unwrap_or_default()
    };
    let duration: f64 = header("x-duration").parse().unwrap_or(0.0);
    let folder = header("x-folder");
    let folder = if folder.is_empty() { "General".to_string() } else { folder };
    let lib = state(&app).library.add_capture(wav, &header("x-name"), &folder, duration)?;
    library_changed(&app, &lib);
    Ok(lib)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%' && i + 2 < bytes.len())
            .then(|| std::str::from_utf8(&bytes[i + 1..i + 3]).ok())
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(b) => {
                out.push(b);
                i += 3;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[tauri::command]
pub fn library_update_sound(app: AppHandle, patch: Value) -> Res<Library> {
    let lib = state(&app).library.update_sound(&patch)?;
    library_changed(&app, &lib);
    Ok(lib)
}

#[tauri::command]
pub fn library_remove_sound(app: AppHandle, id: String) -> Res<Library> {
    let st = state(&app);
    st.engine.stop_clip(&id);
    st.engine.stop_clip(&format!("preview:{id}"));
    let lib = st.library.remove_sound(&id)?;
    st.engine.invalidate(&id);
    library_changed(&app, &lib);
    Ok(lib)
}

#[tauri::command]
pub fn library_add_folder(app: AppHandle, name: String) -> Res<Library> {
    let lib = state(&app).library.add_folder(&name)?;
    library_changed(&app, &lib);
    Ok(lib)
}

#[tauri::command]
pub fn library_remove_folder(app: AppHandle, name: String) -> Res<Library> {
    let lib = state(&app).library.remove_folder(&name)?;
    library_changed(&app, &lib);
    Ok(lib)
}

#[derive(Serialize)]
pub struct VoicemodScan {
    found: usize,
}

#[tauri::command]
pub async fn library_scan_voicemod(app: AppHandle) -> Res<VoicemodScan> {
    blocking(move || VoicemodScan { found: state(&app).library.scan_voicemod() }).await
}

#[derive(Serialize)]
pub struct VoicemodImport {
    library: Library,
    imported: usize,
}

#[tauri::command]
pub async fn library_import_voicemod(app: AppHandle) -> Res<VoicemodImport> {
    let st = state(&app);
    let (library, imported) = st.library.import_voicemod(&st.tools).await?;
    library_changed(&app, &library);
    Ok(VoicemodImport { library, imported })
}

#[tauri::command]
pub async fn dialog_pick_audio(app: AppHandle) -> Res<Vec<String>> {
    blocking(move || {
        app.dialog()
            .file()
            .set_title("Import sounds")
            .add_filter(
                "Audio and sound packs",
                &["mp3", "wav", "ogg", "flac", "m4a", "aac", "opus", "webm", "mp4", "mkv", packs::EXTENSION],
            )
            .blocking_pick_files()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|f| f.into_path().ok())
            .map(|p| p.to_string_lossy().into_owned())
            .collect()
    })
    .await
}

// ── Community catalog ───────────────────────────────────────────────────────

#[tauri::command]
pub async fn community_search(app: AppHandle, search: String, page: u32) -> Res<CommunityPage> {
    tuna::search(&state(&app).http, &search, page).await
}

/// Download and play a catalog sound (key `tuna:<id>`). Calling it again
/// while that preview is playing stops it instead. Returns whether it is
/// now playing.
#[tauri::command]
pub async fn community_preview(app: AppHandle, id: String, url: String) -> Res<bool> {
    let st = state(&app);
    let key = format!("tuna:{id}");
    if st.engine.is_playing(&key) {
        st.engine.stop_clip(&key);
        return Ok(false);
    }
    let data = match st.engine.cached(&key) {
        Some(data) => data,
        None => {
            let bytes = tuna::fetch_audio(&st.http, &url).await?;
            let ext = url.rsplit('.').next().map(str::to_string);
            let samples = blocking(move || decode::decode_bytes(bytes, ext.as_deref())).await??;
            let data = Arc::new(samples);
            st.engine.cache(&key, data.clone());
            data
        }
    };
    // One preview at a time.
    for other in st.engine.active_keys() {
        if other.starts_with("tuna:") {
            st.engine.stop_clip(&other);
        }
    }
    let volume = st.settings.lock().preview_volume;
    st.engine.play_clip(&key, data, volume, PlayMode::OneShot, (None, None));
    Ok(true)
}

#[tauri::command]
pub async fn community_add(app: AppHandle, name: String, url: String, folder: String) -> Res<Library> {
    let st = state(&app);
    let bytes = tuna::fetch_audio(&st.http, &url).await?;
    let lib = st.library.add_community_sound(&st.tools, &name, &url, bytes, &folder).await?;
    library_changed(&app, &lib);
    Ok(lib)
}

// ── Devices, routing, sharing ───────────────────────────────────────────────

#[tauri::command]
pub async fn devices_list() -> Res<Vec<DeviceInfo>> {
    blocking(devices::list_devices).await
}

#[tauri::command]
pub fn router_status(app: AppHandle) -> RouterStatus {
    state(&app).router.lock().clone()
}

/// Re-detect the cable and repair device streams; returns the fresh status.
#[tauri::command]
pub async fn router_refresh(app: AppHandle) -> Res<RouterStatus> {
    blocking(move || {
        app::refresh_audio(&app);
        let status = state(&app).router.lock().clone();
        status
    })
    .await
}

#[tauri::command]
pub fn loopback_status(app: AppHandle) -> LoopbackStatus {
    state(&app).loopback.lock().clone()
}

#[tauri::command]
pub async fn loopback_list_processes() -> Res<Vec<ProcessInfo>> {
    blocking(devices::list_audio_processes).await
}

#[tauri::command]
pub async fn vbcable_install(app: AppHandle) -> Res<&'static str> {
    let st = state(&app);
    Ok(vbcable::install(&app, &st.http, st.resource_dir.clone(), &st.data_dir).await)
}

#[tauri::command]
pub fn tools_status(app: AppHandle) -> ToolStatus {
    state(&app).tools.status()
}

#[tauri::command]
pub async fn tools_install_deps(app: AppHandle) -> Res<ToolStatus> {
    Ok(state(&app).tools.ensure_deps(&app).await)
}

// ── Playback ────────────────────────────────────────────────────────────────

/// `hold`: "down" / "up" for press-and-hold pads, omitted for a plain click.
#[tauri::command]
pub async fn pad_trigger(app: AppHandle, id: String, hold: Option<String>) -> Res<()> {
    blocking(move || {
        let sound = state(&app).library.sound(&id).ok_or("That sound no longer exists.")?;
        let hold = match hold.as_deref() {
            Some("down") => Some(Hold::Down),
            Some("up") => Some(Hold::Up),
            _ => None,
        };
        app::trigger_pad(&app, &sound, hold)
    })
    .await?
}

#[tauri::command]
pub fn clip_stop(app: AppHandle, key: String) {
    state(&app).engine.stop_clip(&key);
}

#[tauri::command]
pub fn clips_stop_all(app: AppHandle) {
    state(&app).engine.stop_all_clips();
}

#[tauri::command]
pub fn clips_active(app: AppHandle) -> Vec<String> {
    state(&app).engine.active_keys()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Waveform {
    peaks: Vec<f32>,
    duration_sec: f64,
}

/// Waveform overview + true decoded length for the pad editor.
#[tauri::command]
pub async fn sound_waveform(app: AppHandle, id: String, buckets: usize) -> Res<Waveform> {
    blocking(move || {
        let st = state(&app);
        let sound = st.library.sound(&id).ok_or("That sound no longer exists.")?;
        let data = st.engine.load(&id, &st.library.sound_path(&sound))?;
        Ok(Waveform {
            peaks: decode::peaks(&data, buckets.clamp(16, 4096)),
            duration_sec: data.len() as f64 / 2.0 / decode::ENGINE_RATE as f64,
        })
    })
    .await?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRange {
    start_sec: f64,
    end_sec: f64,
}

#[tauri::command]
pub async fn preview_segment(
    app: AppHandle,
    id: String,
    start_sec: f64,
    end_sec: f64,
    volume: f32,
    through_mic: bool,
) -> Res<PreviewRange> {
    blocking(move || {
        let st = state(&app);
        let sound = st.library.sound(&id).ok_or("That sound no longer exists.")?;
        let data = st.engine.load(&id, &st.library.sound_path(&sound))?;
        let (start_sec, end_sec) =
            st.engine.play_segment_preview(&id, data, volume, start_sec, end_sec, through_mic);
        Ok(PreviewRange { start_sec, end_sec })
    })
    .await?
}

/// "Test mic": temporarily hear yourself regardless of the saved setting.
#[tauri::command]
pub fn monitor_override(app: AppHandle, on: bool) {
    let st = state(&app);
    st.monitor_override.store(on, Ordering::SeqCst);
    let enabled = on || st.settings.lock().monitor_enabled;
    st.engine.mixer().set_mic_monitor(enabled);
}

/// The spectrum costs an FFT per frame; only compute it while it is on screen.
#[tauri::command]
pub fn spectrum_enable(app: AppHandle, on: bool) {
    state(&app).spectrum_on.store(on, Ordering::SeqCst);
}

// ── Voices ──────────────────────────────────────────────────────────────────

/// After any change to the voices: update the engine (the active voice may
/// have been edited), rebind voice hotkeys, and tell every listener.
fn voices_changed(app: &AppHandle) -> Vec<VoiceInfo> {
    app::refresh_engine(app);
    app::register_hotkeys(app);
    let list = state(app).voices.list();
    let _ = app.emit("voices:changed", &list);
    list
}

/// Every voice the changer offers: built-in first, then the user's own.
#[tauri::command]
pub fn voices_list(app: AppHandle) -> Vec<VoiceInfo> {
    state(&app).voices.list()
}

#[derive(Serialize)]
pub struct VoiceSaved {
    id: String,
    voices: Vec<VoiceInfo>,
}

/// Create a custom voice (no `id`) or update one.
#[tauri::command]
pub fn voice_save(app: AppHandle, id: Option<String>, name: String, params: VoiceParams) -> Res<VoiceSaved> {
    let id = state(&app).voices.upsert(id.as_deref(), &name, params)?;
    Ok(VoiceSaved { id, voices: voices_changed(&app) })
}

#[tauri::command]
pub async fn voice_delete(app: AppHandle, id: String) -> Res<Vec<VoiceInfo>> {
    blocking(move || {
        state(&app).voices.remove(&id)?;
        // Deleting the voice in use turns the changer off rather than leaving
        // the settings pointing at nothing.
        if state(&app).settings.lock().voice.voice_id == id {
            app::apply_settings(&app, &serde_json::json!({ "voice": { "enabled": false, "voiceId": "deep" } }));
        }
        Ok(voices_changed(&app))
    })
    .await?
}

#[tauri::command]
pub fn voice_set_hotkey(app: AppHandle, id: String, hotkey: Option<String>) -> Res<Vec<VoiceInfo>> {
    state(&app).voices.set_hotkey(&id, hotkey.as_deref())?;
    Ok(voices_changed(&app))
}

/// Audition unsaved settings from the editor (None ends the audition).
#[tauri::command]
pub fn voice_preview(app: AppHandle, params: Option<VoiceParams>) {
    *state(&app).voice_preview.lock() = params.map(VoiceParams::sanitized);
    app::refresh_engine(&app);
}

fn voice_by_id(app: &AppHandle, id: &str) -> Res<VoiceInfo> {
    state(app).voices.list().into_iter().find(|v| v.id == id).ok_or("That voice no longer exists.".to_string())
}

/// The voice as a one-line code to paste to a friend.
#[tauri::command]
pub fn voice_export_code(app: AppHandle, id: String) -> Res<String> {
    let v = voice_by_id(&app, &id)?;
    Ok(voices::to_code(&v.name, &v.params))
}

/// Save the voice as a `.pbvoice` file. Returns false if the dialog was cancelled.
#[tauri::command]
pub async fn voice_export_file(app: AppHandle, id: String) -> Res<bool> {
    blocking(move || {
        let v = voice_by_id(&app, &id)?;
        let file_name: String =
            v.name.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' }).collect();
        let Some(path) = app
            .dialog()
            .file()
            .set_title("Save voice")
            .set_file_name(format!("{}.pbvoice", file_name.trim()))
            .add_filter("PatchBay voice", &["pbvoice"])
            .blocking_save_file()
            .and_then(|f| f.into_path().ok())
        else {
            return Ok(false);
        };
        std::fs::write(&path, voices::to_file_text(&v.name, &v.params))
            .map_err(|e| format!("Couldn't save the voice: {e}"))?;
        Ok(true)
    })
    .await?
}

fn import_voice(app: &AppHandle, text: &str) -> Res<VoiceSaved> {
    let (name, params) = voices::parse_shared(text)?;
    let id = state(app).voices.upsert(None, &name, params)?;
    Ok(VoiceSaved { id, voices: voices_changed(app) })
}

/// Add a voice from a pasted code (or pasted file contents).
#[tauri::command]
pub fn voice_import_code(app: AppHandle, text: String) -> Res<VoiceSaved> {
    import_voice(&app, &text)
}

/// Pick a `.pbvoice` file and add it. Returns None if the dialog was cancelled.
#[tauri::command]
pub async fn voice_import_file(app: AppHandle) -> Res<Option<VoiceSaved>> {
    blocking(move || {
        let Some(path) = app
            .dialog()
            .file()
            .set_title("Import voice")
            .add_filter("PatchBay voice", &["pbvoice", "json", "txt"])
            .blocking_pick_file()
            .and_then(|f| f.into_path().ok())
        else {
            return Ok(None);
        };
        // A voice is tiny; refuse to slurp something that clearly is not one.
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(u64::MAX);
        if size > 64 * 1024 {
            return Err("That isn't a PatchBay voice.".to_string());
        }
        let text = std::fs::read_to_string(&path).map_err(|_| "That isn't a PatchBay voice.".to_string())?;
        import_voice(&app, &text).map(Some)
    })
    .await?
}

// ── Live capture ────────────────────────────────────────────────────────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureState {
    armed: bool,
    recording: bool,
    record_started_at: Option<f64>,
    pending: bool,
}

#[tauri::command]
pub fn capture_state(app: AppHandle) -> CaptureState {
    let st = state(&app);
    let (armed, recording) = {
        let m = st.engine.mixer();
        (m.capture_source().is_some(), m.is_recording())
    };
    let record_started_at = *st.record_started.lock();
    let pending = st.pending_clip.lock().is_some();
    CaptureState { armed, recording, record_started_at, pending }
}

#[tauri::command]
pub async fn capture_arm(app: AppHandle, on: bool) -> Res<CaptureState> {
    blocking(move || {
        let st = state(&app);
        if on {
            app::arm_capture(&app);
        } else {
            st.engine.disarm_capture();
            *st.record_started.lock() = None;
        }
        app::sync_loopback(&app);
        let _ = app.emit("capture:state", ());
        capture_state(app)
    })
    .await
}

#[tauri::command]
pub fn capture_clip_that(app: AppHandle) {
    app::clip_that(&app);
}

#[tauri::command]
pub fn capture_toggle_record(app: AppHandle) {
    app::toggle_record(&app);
}

/// Hand the pending clip to the trim dialog as raw little-endian f32
/// interleaved stereo at 48 kHz (empty when there is none).
#[tauri::command]
pub fn capture_take_pending(app: AppHandle) -> Response {
    let clip = state(&app).pending_clip.lock().take().unwrap_or_default();
    let mut bytes = Vec::with_capacity(clip.len() * 4);
    for s in clip {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    Response::new(bytes)
}

// ── Updates ─────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn app_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
pub fn update_info(app: AppHandle) -> Option<UpdateInfo> {
    state(&app).update_info.lock().clone()
}

#[tauri::command]
pub async fn update_check(app: AppHandle) -> Res<Option<UpdateInfo>> {
    updater::check(&app, true).await
}

#[tauri::command]
pub async fn update_install(app: AppHandle) -> Res<()> {
    updater::install(&app).await
}

#[tauri::command]
pub fn app_quit(app: AppHandle) {
    app::quit(&app);
}

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn header_values_decode() {
        assert_eq!(percent_decode("Air%20horn%20%F0%9F%93%A3"), "Air horn 📣");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%zzb"), "a%zzb");
        assert_eq!(percent_decode(""), "");
    }
}
