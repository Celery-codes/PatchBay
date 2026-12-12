//! The sound library: `library.json` plus the audio files in `sounds/`.
//!
//! Every import is normalised to 48 kHz 16-bit stereo WAV so playback never
//! resamples. The built-in decoder handles the common formats; ffmpeg (when
//! present) covers the rest; with neither, the original file is kept and
//! decoded at play time if possible.

use std::path::{Path, PathBuf};

use parking_lot::Mutex;

use crate::audio::{decode, Engine};
use crate::packs::{Pack, PackSound, PackWriter};
use crate::tools::Tools;
use crate::types::{Library, Sound};
use crate::voicemod;

pub struct LibraryStore {
    path: PathBuf,
    sounds_dir: PathBuf,
    lib: Mutex<Library>,
}

fn now_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}

fn new_sound(name: &str, file: String, source: &str, folder: &str) -> Sound {
    Sound {
        id: uuid::Uuid::new_v4().to_string(),
        name: name.to_string(),
        file,
        folder: folder.to_string(),
        color: None,
        icon: None,
        hotkey: None,
        volume: 1.0,
        mode: "oneshot".to_string(),
        duration_sec: None,
        trim_start_sec: None,
        trim_end_sec: None,
        source: source.to_string(),
        origin_path: None,
        created_at: now_ms(),
    }
}

/// Result of bringing one piece of audio into `sounds/`.
struct Ingested {
    file: String,
    duration_sec: Option<f64>,
}

/// What became of a sound pack that was imported.
#[derive(Debug, Default, PartialEq)]
pub struct PackImport {
    pub name: String,
    pub added: usize,
    /// Sounds the library already had.
    pub already: usize,
    pub failed: usize,
}

impl PackImport {
    /// One line for the UI.
    pub fn summary(&self) -> String {
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let mut text = if self.added == 0 {
            format!("You already have every sound in “{}”.", self.name)
        } else {
            let mut t = format!("Added {} sound{} from “{}”.", self.added, plural(self.added), self.name);
            if self.already > 0 {
                t.push_str(&format!(" {} already in your library.", self.already));
            }
            t
        };
        if self.failed > 0 {
            text.push_str(&format!(" {} couldn't be read.", self.failed));
        }
        text
    }
}

/// Prefix of `origin_path` for a sound that came from a pack; the rest is the
/// id the sound had where it was first shared from.
const SHARED_ORIGIN: &str = "shared:";

impl LibraryStore {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join("library.json");
        let sounds_dir = data_dir.join("sounds");
        let _ = std::fs::create_dir_all(&sounds_dir);
        let lib = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| match serde_json::from_str::<Library>(&text) {
                Ok(lib) => Some(lib),
                Err(e) => {
                    // Keep the unreadable file for recovery instead of
                    // silently overwriting someone's library.
                    eprintln!("[library] could not parse library.json: {e}");
                    let _ = std::fs::copy(&path, path.with_extension("json.corrupt"));
                    None
                }
            })
            .unwrap_or_default();
        Self { path, sounds_dir, lib: Mutex::new(lib) }
    }

    pub fn get(&self) -> Library {
        self.lib.lock().clone()
    }

    pub fn sound(&self, id: &str) -> Option<Sound> {
        self.lib.lock().sounds.iter().find(|s| s.id == id).cloned()
    }

    pub fn sound_path(&self, sound: &Sound) -> PathBuf {
        // `file` is a bare name; never let it climb out of the sounds folder.
        let name = Path::new(&sound.file).file_name().unwrap_or_default();
        self.sounds_dir.join(name)
    }

    fn save(&self, lib: &Library) -> Result<(), String> {
        let text = serde_json::to_string_pretty(lib).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, text).map_err(|e| format!("could not save library: {e}"))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| format!("could not save library: {e}"))
    }

    /// Apply a change and persist it. Returns the updated library.
    fn mutate(&self, f: impl FnOnce(&mut Library)) -> Result<Library, String> {
        let mut lib = self.lib.lock();
        f(&mut lib);
        self.save(&lib)?;
        Ok(lib.clone())
    }

    /// Normalise audio bytes into the sounds folder.
    async fn ingest(&self, tools: &Tools, raw: Vec<u8>, ext: &str) -> Result<Ingested, String> {
        let (bytes, ext) = match voicemod::deobfuscate(&raw) {
            Some(decoded) => (decoded, "ogg".to_string()),
            None => (raw, ext.trim_start_matches('.').to_ascii_lowercase()),
        };
        let id = uuid::Uuid::new_v4().to_string();
        let wav_name = format!("{id}.wav");
        let wav_path = self.sounds_dir.join(&wav_name);

        // 1. Built-in decoder.
        let (bytes, native) = {
            let ext = ext.clone();
            let wav_path = wav_path.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let result = decode::decode_bytes(bytes.clone(), Some(&ext)).and_then(|samples| {
                    decode::write_wav(&wav_path, &samples)?;
                    Ok(samples.len() as f64 / 2.0 / decode::ENGINE_RATE as f64)
                });
                (bytes, result)
            })
            .await
            .map_err(|e| e.to_string())?
        };
        if let Ok(duration) = native {
            return Ok(Ingested { file: wav_name, duration_sec: Some(duration) });
        }
        let _ = std::fs::remove_file(&wav_path);

        // 2. ffmpeg, for formats the built-in decoder doesn't know.
        let staged = std::env::temp_dir().join(format!("pb-ingest-{id}.{}", if ext.is_empty() { "bin" } else { &ext }));
        std::fs::write(&staged, &bytes).map_err(|e| e.to_string())?;
        let converted = tools.convert_to_48k_wav(&staged, &wav_path).await;
        let _ = std::fs::remove_file(&staged);
        match converted {
            Ok(true) => return Ok(Ingested { file: wav_name, duration_sec: wav_duration(&wav_path) }),
            Ok(false) => {}
            Err(e) => eprintln!("[library] ffmpeg convert failed, keeping original: {e}"),
        }
        let _ = std::fs::remove_file(&wav_path);

        // 3. Keep the original bytes under an extension that reflects the real container.
        if !voicemod::has_audio_magic(&bytes) {
            return Err("That file isn't audio PatchBay can read.".to_string());
        }
        let file = format!("{id}.{}", if ext.is_empty() { "bin" } else { &ext });
        std::fs::write(self.sounds_dir.join(&file), &bytes).map_err(|e| e.to_string())?;
        Ok(Ingested { file, duration_sec: None })
    }

    async fn ingest_path(&self, tools: &Tools, src: &Path) -> Result<Ingested, String> {
        let raw = tokio::fs::read(src)
            .await
            .map_err(|e| format!("could not read {}: {e}", src.display()))?;
        let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("").to_string();
        self.ingest(tools, raw, &ext).await
    }

    /// Import local files. Files that can't be read are skipped and reported.
    pub async fn import_files(&self, tools: &Tools, paths: Vec<String>, folder: &str) -> Result<Library, String> {
        let mut added = Vec::new();
        let mut failures = Vec::new();
        for src in &paths {
            let src_path = Path::new(src);
            match self.ingest_path(tools, src_path).await {
                Ok(ing) => {
                    let name = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("Sound");
                    let mut sound = new_sound(name, ing.file, "import", folder);
                    sound.duration_sec = ing.duration_sec;
                    sound.origin_path = Some(src.clone());
                    added.push(sound);
                }
                Err(e) => failures.push(format!(
                    "{}: {e}",
                    src_path.file_name().and_then(|s| s.to_str()).unwrap_or(src)
                )),
            }
        }
        let all_failed = added.is_empty() && !failures.is_empty();
        let lib = self.mutate(|lib| {
            if !added.is_empty() && !lib.folders.iter().any(|f| f == folder) {
                lib.folders.push(folder.to_string());
            }
            lib.sounds.extend(added);
        })?;
        if all_failed {
            return Err(failures.join("; "));
        }
        Ok(lib)
    }

    fn pending_voicemod(&self) -> Vec<voicemod::VoicemodFile> {
        let imported: Vec<String> = self
            .lib
            .lock()
            .sounds
            .iter()
            .filter_map(|s| s.origin_path.as_ref().map(|p| p.to_lowercase()))
            .collect();
        voicemod::scan()
            .into_iter()
            .filter(|f| !imported.contains(&f.path.to_string_lossy().to_lowercase()))
            .collect()
    }

    pub fn scan_voicemod(&self) -> usize {
        self.pending_voicemod().len()
    }

    pub async fn import_voicemod(&self, tools: &Tools) -> Result<(Library, usize), String> {
        let pending = self.pending_voicemod();
        if pending.is_empty() {
            return Ok((self.get(), 0));
        }
        let folder = "Voicemod";
        let mut added = Vec::new();
        for vm in pending {
            let Ok(ing) = self.ingest_path(tools, &vm.path).await else { continue };
            // V3 cache names are opaque; fall back to the file's date so pads
            // stay tellable apart.
            let name = vm.name.clone().unwrap_or_else(|| {
                let date = vm
                    .modified
                    .map(|t| chrono::DateTime::<chrono::Local>::from(t).format("%Y-%m-%d").to_string())
                    .unwrap_or_default();
                format!("Voicemod clip {date}").trim().to_string()
            });
            let mut sound = new_sound(&name, ing.file, "import", folder);
            sound.duration_sec = ing.duration_sec;
            sound.origin_path = Some(vm.path.to_string_lossy().into_owned());
            added.push(sound);
        }
        let count = added.len();
        let lib = self.mutate(|lib| {
            if count > 0 && !lib.folders.iter().any(|f| f == folder) {
                lib.folders.push(folder.to_string());
            }
            lib.sounds.extend(added);
        })?;
        Ok((lib, count))
    }

    pub async fn import_url(&self, tools: &Tools, url: &str, folder: &str) -> Result<Library, String> {
        let id = uuid::Uuid::new_v4().to_string();
        let staging = std::env::temp_dir().join(format!("pb-url-{id}"));
        std::fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let result = async {
            let downloaded = tools.download_audio(url, &staging, &id).await?;
            self.ingest_path(tools, &downloaded).await
        }
        .await;
        let _ = std::fs::remove_dir_all(&staging);
        let ing = result?;

        let name = reqwest::Url::parse(url)
            .ok()
            .and_then(|u| {
                u.path_segments()
                    .and_then(|s| s.filter(|p| !p.is_empty()).last().map(str::to_string))
            })
            .unwrap_or_else(|| "Imported clip".to_string());
        let mut sound = new_sound(&name, ing.file, "url", folder);
        sound.duration_sec = ing.duration_sec;
        sound.origin_path = Some(url.to_string());
        self.mutate(|lib| lib.sounds.push(sound))
    }

    /// Add a community sound downloaded as raw bytes. Dedupes on the source URL.
    pub async fn add_community_sound(
        &self,
        tools: &Tools,
        name: &str,
        origin_url: &str,
        bytes: Vec<u8>,
        folder: &str,
    ) -> Result<Library, String> {
        if self.lib.lock().sounds.iter().any(|s| s.origin_path.as_deref() == Some(origin_url)) {
            return Ok(self.get());
        }
        let ext = reqwest::Url::parse(origin_url)
            .ok()
            .and_then(|u| Path::new(u.path()).extension().and_then(|e| e.to_str()).map(str::to_string))
            .unwrap_or_else(|| "mp3".to_string());
        let ing = self.ingest(tools, bytes, &ext).await?;
        let mut sound = new_sound(name, ing.file, "url", folder);
        sound.duration_sec = ing.duration_sec;
        sound.origin_path = Some(origin_url.to_string());
        self.mutate(|lib| {
            if !lib.folders.iter().any(|f| f == folder) {
                lib.folders.push(folder.to_string());
            }
            lib.sounds.push(sound);
        })
    }

    /// Write sounds into a pack file for a friend. Audio is cropped to what
    /// the pad plays and, when ffmpeg is installed, compressed so the file is
    /// small enough to send in a chat. Returns how many sounds went in.
    pub async fn export_pack(
        &self,
        tools: &Tools,
        ids: &[String],
        name: &str,
        keep_folders: bool,
        dest: &Path,
    ) -> Result<usize, String> {
        let work = std::env::temp_dir().join(format!("pb-share-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        let result = self.write_pack(tools, ids, name, keep_folders, dest, &work).await;
        let _ = std::fs::remove_dir_all(&work);
        if result.is_err() {
            let _ = std::fs::remove_file(dest);
        }
        result
    }

    async fn write_pack(
        &self,
        tools: &Tools,
        ids: &[String],
        name: &str,
        keep_folders: bool,
        dest: &Path,
        work: &Path,
    ) -> Result<usize, String> {
        let mut writer = PackWriter::create(dest, name)?;
        let (wav, ogg) = (work.join("clip.wav"), work.join("clip.ogg"));
        for id in ids {
            if writer.is_full() {
                break;
            }
            let Some(sound) = self.sound(id) else { continue };
            let src = self.sound_path(&sound);
            let mut shared = PackSound {
                // A sound that was itself imported from a pack keeps the id it
                // was first shared under, so passing it on is still recognised.
                id: sound
                    .origin_path
                    .as_deref()
                    .and_then(|o| o.strip_prefix(SHARED_ORIGIN))
                    .unwrap_or(&sound.id)
                    .to_string(),
                name: sound.name.clone(),
                file: String::new(),
                folder: keep_folders.then(|| sound.folder.clone()),
                color: sound.color.clone(),
                icon: sound.icon.clone(),
                volume: sound.volume,
                mode: sound.mode.clone(),
                trim_start_sec: sound.trim_start_sec,
                trim_end_sec: sound.trim_end_sec,
            };

            // Decode and crop, so the pack holds only what the pad plays.
            let cropped = {
                let (src, wav) = (src.clone(), wav.clone());
                let trim = (sound.trim_start_sec, sound.trim_end_sec);
                tauri::async_runtime::spawn_blocking(move || {
                    let samples = decode::decode_file(&src)?;
                    let (start, end, _) = Engine::clamp_trim(samples.len() / 2, trim.0, trim.1);
                    let part = if end > start { &samples[start * 2..end * 2] } else { &samples[..] };
                    decode::write_wav(&wav, part)
                })
                .await
                .map_err(|e| e.to_string())?
            };
            let (ext, audio) = match cropped {
                Ok(()) => {
                    shared.trim_start_sec = None;
                    shared.trim_end_sec = None;
                    let _ = std::fs::remove_file(&ogg);
                    match tools.encode_ogg(&wav, &ogg).await {
                        Ok(true) => ("ogg".to_string(), std::fs::read(&ogg)),
                        Ok(false) => ("wav".to_string(), std::fs::read(&wav)),
                        Err(e) => {
                            eprintln!("[library] could not compress {}: {e}", sound.name);
                            ("wav".to_string(), std::fs::read(&wav))
                        }
                    }
                }
                // Audio only ffmpeg can read, on a PC without it: send the
                // file as it is and let the crop travel alongside.
                Err(_) => {
                    let ext: String = src
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("bin")
                        .chars()
                        .filter(char::is_ascii_alphanumeric)
                        .collect::<String>()
                        .to_ascii_lowercase();
                    (ext, std::fs::read(&src))
                }
            };
            let Ok(audio) = audio else { continue };
            writer.add(shared, &ext, &audio)?;
        }
        let count = writer.len();
        if count == 0 {
            return Err("Those sounds couldn't be read, so there is nothing to share.".to_string());
        }
        writer.finish()?;
        Ok(count)
    }

    /// Add the sounds of a pack a friend shared. A sound with no folder of
    /// its own goes into `folder`; sounds already in the library are skipped.
    pub async fn import_pack(&self, tools: &Tools, path: &Path, folder: &str) -> Result<(Library, PackImport), String> {
        let mut pack = Pack::open(path)?;
        let mut report = PackImport { name: pack.name.clone(), ..Default::default() };
        let mut added: Vec<Sound> = Vec::new();
        for shared in pack.sounds.clone() {
            let origin = (!shared.id.is_empty()).then(|| format!("{SHARED_ORIGIN}{}", shared.id));
            if let Some(origin) = &origin {
                let is_it = |s: &Sound| s.id == shared.id || s.origin_path.as_ref() == Some(origin);
                let have = self.lib.lock().sounds.iter().any(is_it) || added.iter().any(is_it);
                if have {
                    report.already += 1;
                    continue;
                }
            }
            let Ok(bytes) = pack.audio(&shared) else {
                report.failed += 1;
                continue;
            };
            let Ok(ing) = self.ingest(tools, bytes, shared.extension()).await else {
                report.failed += 1;
                continue;
            };
            let mut sound = new_sound(&shared.name, ing.file, "import", shared.folder.as_deref().unwrap_or(folder));
            sound.duration_sec = ing.duration_sec;
            sound.color = shared.color;
            sound.icon = shared.icon;
            sound.volume = shared.volume;
            sound.mode = shared.mode;
            sound.trim_start_sec = shared.trim_start_sec;
            sound.trim_end_sec = shared.trim_end_sec;
            sound.origin_path = origin;
            added.push(sound);
        }
        if added.is_empty() && report.already == 0 {
            return Err(format!("None of the sounds in “{}” could be read.", report.name));
        }
        report.added = added.len();
        let lib = self.mutate(|lib| {
            for sound in &added {
                if !lib.folders.contains(&sound.folder) {
                    lib.folders.push(sound.folder.clone());
                }
            }
            lib.sounds.extend(added);
        })?;
        Ok((lib, report))
    }

    /// Save a capture (48 kHz WAV bytes from the trim dialog) into the library.
    pub fn add_capture(&self, wav: &[u8], name: &str, folder: &str, duration_sec: f64) -> Result<Library, String> {
        if !wav.starts_with(b"RIFF") {
            return Err("Capture data was not a WAV file.".to_string());
        }
        let id = uuid::Uuid::new_v4().to_string();
        let file = format!("{id}.wav");
        std::fs::write(self.sounds_dir.join(&file), wav).map_err(|e| format!("could not save clip: {e}"))?;
        let name = if name.trim().is_empty() { "Captured clip" } else { name.trim() };
        let mut sound = new_sound(name, file, "capture", folder);
        sound.duration_sec = Some(duration_sec);
        self.mutate(|lib| lib.sounds.push(sound))
    }

    /// Repair sounds that were copied to disk while still Voicemod-obfuscated
    /// (they play as silence). Safe on every startup: real audio never matches.
    /// Returns the ids that were fixed.
    pub async fn repair_obfuscated(&self, tools: &Tools) -> Vec<String> {
        let sounds = self.lib.lock().sounds.clone();
        let mut fixed: Vec<(String, String, Option<f64>)> = Vec::new();
        for sound in sounds {
            let on_disk = self.sound_path(&sound);
            // The magic check only needs the head; don't read every file whole.
            let mut head = [0u8; 12];
            let read_head = std::fs::File::open(&on_disk)
                .and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head));
            if read_head.is_err() || voicemod::has_audio_magic(&head) {
                continue;
            }
            let Ok(raw) = std::fs::read(&on_disk) else { continue };
            if voicemod::deobfuscate(&raw).is_none() {
                continue;
            }
            if let Ok(ing) = self.ingest(tools, raw, "ogg").await {
                let _ = std::fs::remove_file(&on_disk);
                fixed.push((sound.id.clone(), ing.file, ing.duration_sec));
            }
        }
        if fixed.is_empty() {
            return Vec::new();
        }
        let ids = fixed.iter().map(|f| f.0.clone()).collect();
        let _ = self.mutate(|lib| {
            for (id, file, duration) in fixed {
                if let Some(s) = lib.sounds.iter_mut().find(|s| s.id == id) {
                    s.file = file;
                    if duration.is_some() {
                        s.duration_sec = duration;
                    }
                }
            }
        });
        ids
    }

    /// Merge a partial sound (must carry `id`) over the stored one.
    pub fn update_sound(&self, patch: &serde_json::Value) -> Result<Library, String> {
        let id = patch.get("id").and_then(|v| v.as_str()).ok_or("missing sound id")?.to_string();
        let mut lib = self.lib.lock();
        let Some(idx) = lib.sounds.iter().position(|s| s.id == id) else {
            return Ok(lib.clone());
        };
        let mut value = serde_json::to_value(&lib.sounds[idx]).map_err(|e| e.to_string())?;
        if let (Some(obj), Some(p)) = (value.as_object_mut(), patch.as_object()) {
            for (k, v) in p {
                // The file a pad points at is not editable from the UI.
                if k != "file" {
                    obj.insert(k.clone(), v.clone());
                }
            }
        }
        let mut updated: Sound =
            serde_json::from_value(value).map_err(|e| format!("invalid sound update: {e}"))?;
        updated.volume = updated.volume.clamp(0.0, 4.0);
        lib.sounds[idx] = updated;
        self.save(&lib)?;
        Ok(lib.clone())
    }

    pub fn remove_sound(&self, id: &str) -> Result<Library, String> {
        let removed = self.sound(id);
        let lib = self.mutate(|lib| lib.sounds.retain(|s| s.id != id))?;
        if let Some(sound) = removed {
            let _ = std::fs::remove_file(self.sound_path(&sound));
        }
        Ok(lib)
    }

    pub fn add_folder(&self, name: &str) -> Result<Library, String> {
        let name = name.trim().to_string();
        self.mutate(|lib| {
            if !name.is_empty() && !lib.folders.contains(&name) {
                lib.folders.push(name);
            }
        })
    }

    pub fn remove_folder(&self, name: &str) -> Result<Library, String> {
        self.mutate(|lib| {
            lib.folders.retain(|f| f != name);
            if lib.folders.is_empty() {
                lib.folders.push("General".to_string());
            }
            let fallback = lib.folders[0].clone();
            for s in lib.sounds.iter_mut().filter(|s| s.folder == name) {
                s.folder = fallback.clone();
            }
        })
    }
}

fn wav_duration(path: &Path) -> Option<f64> {
    let reader = hound::WavReader::open(path).ok()?;
    let spec = reader.spec();
    Some(reader.duration() as f64 / spec.sample_rate as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store() -> (LibraryStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!("pb-lib-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        (LibraryStore::load(&dir), dir)
    }

    fn wav_bytes(seconds: f32) -> Vec<u8> {
        let dir = std::env::temp_dir().join(format!("pb-wav-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("a.wav");
        let n = (48_000.0 * seconds) as usize;
        let samples: Vec<f32> = (0..n).flat_map(|i| [(i as f32 * 0.05).sin() * 0.4; 2]).collect();
        decode::write_wav(&p, &samples).unwrap();
        let bytes = std::fs::read(&p).unwrap();
        std::fs::remove_dir_all(&dir).ok();
        bytes
    }

    #[test]
    fn capture_add_update_remove_persist_across_reload() {
        let (store, dir) = temp_store();
        let lib = store.add_capture(&wav_bytes(0.25), "  ", "General", 0.25).unwrap();
        assert_eq!(lib.sounds.len(), 1);
        let s = lib.sounds[0].clone();
        assert_eq!(s.name, "Captured clip");
        assert!(store.sound_path(&s).is_file());

        let lib = store
            .update_sound(&serde_json::json!({
                "id": s.id, "name": "Boop", "hotkey": "Control+1", "trimStartSec": 0.1,
                "file": "..\\..\\evil.wav"
            }))
            .unwrap();
        assert_eq!(lib.sounds[0].name, "Boop");
        assert_eq!(lib.sounds[0].trim_start_sec, Some(0.1));
        assert_eq!(lib.sounds[0].file, s.file, "file is not editable");

        let reloaded = LibraryStore::load(&dir);
        assert_eq!(reloaded.get(), lib, "library survives a restart");

        let path = store.sound_path(&s);
        let lib = store.remove_sound(&s.id).unwrap();
        assert!(lib.sounds.is_empty());
        assert!(!path.exists(), "audio file is deleted with the pad");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_shared_pack_carries_sounds_to_another_library() {
        let (alice, a_dir) = temp_store();
        let (bob, b_dir) = temp_store();
        let tools = Tools::new(None, &a_dir, reqwest::Client::new());
        tauri::async_runtime::block_on(async {
            alice.add_folder("Memes").unwrap();
            let id = alice.add_capture(&wav_bytes(1.0), "Horn", "Memes", 1.0).unwrap().sounds[0].id.clone();
            alice
                .update_sound(&serde_json::json!({
                    "id": id, "color": "#f87171", "icon": "📣", "volume": 0.5, "mode": "hold",
                    "hotkey": "Control+1", "trimStartSec": 0.25, "trimEndSec": 0.75
                }))
                .unwrap();
            let pack = a_dir.join("Memes.pbsounds");
            let ids = [id.clone(), "gone".to_string()];
            assert_eq!(alice.export_pack(&tools, &ids, "Memes", true, &pack).await.unwrap(), 1);

            let (lib, report) = bob.import_pack(&tools, &pack, "General").await.unwrap();
            assert_eq!(report, PackImport { name: "Memes".into(), added: 1, already: 0, failed: 0 });
            assert_eq!(lib.folders, vec!["General".to_string(), "Memes".to_string()]);
            let s = lib.sounds[0].clone();
            assert_eq!((s.name.as_str(), s.folder.as_str(), s.mode.as_str()), ("Horn", "Memes", "hold"));
            assert_eq!((s.color.as_deref(), s.icon.as_deref(), s.volume), (Some("#f87171"), Some("📣"), 0.5));
            assert_eq!(s.hotkey, None, "hotkeys are never shared");
            assert_ne!(s.id, id);
            // The crop was applied to the audio itself, so none travels with it.
            assert_eq!((s.trim_start_sec, s.trim_end_sec), (None, None));
            let seconds = s.duration_sec.unwrap();
            assert!((seconds - 0.5).abs() < 0.05, "cropped to half a second, got {seconds}");
            assert!(bob.sound_path(&s).is_file());

            // Importing it again adds nothing.
            let (lib, report) = bob.import_pack(&tools, &pack, "General").await.unwrap();
            assert_eq!((lib.sounds.len(), report.added, report.already), (1, 0, 1));
            assert!(report.summary().contains("already have"));

            // Passed on by Bob, it is still recognised as the sound Alice has.
            let passed_on = b_dir.join("From Bob.pbsounds");
            bob.export_pack(&tools, &[s.id.clone()], "From Bob", false, &passed_on).await.unwrap();
            let (lib, report) = alice.import_pack(&tools, &passed_on, "General").await.unwrap();
            assert_eq!((lib.sounds.len(), report.already), (1, 1));

            // Without folders, a sound lands where the importer says.
            let (carol, c_dir) = temp_store();
            let (lib, _) = carol.import_pack(&tools, &passed_on, "General").await.unwrap();
            assert_eq!((lib.sounds[0].folder.as_str(), lib.folders.len()), ("General", 1));

            assert!(alice.export_pack(&tools, &["gone".to_string()], "x", false, &pack).await.is_err());
            assert!(!pack.exists(), "a failed export leaves no file behind");
            std::fs::remove_dir_all(&c_dir).ok();
        });
        std::fs::remove_dir_all(&a_dir).ok();
        std::fs::remove_dir_all(&b_dir).ok();
    }

    #[test]
    fn removing_a_folder_moves_its_sounds_and_never_leaves_zero_folders() {
        let (store, dir) = temp_store();
        store.add_folder("Memes").unwrap();
        store.add_capture(&wav_bytes(0.1), "x", "Memes", 0.1).unwrap();
        let lib = store.remove_folder("Memes").unwrap();
        assert_eq!(lib.sounds[0].folder, "General");
        let lib = store.remove_folder("General").unwrap();
        assert_eq!(lib.folders, vec!["General".to_string()]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn sound_path_cannot_escape_the_sounds_folder() {
        let (store, dir) = temp_store();
        let mut s = new_sound("x", "..\\..\\Windows\\win.ini".to_string(), "import", "General");
        assert!(store.sound_path(&s).starts_with(dir.join("sounds")));
        s.file = "C:\\Windows\\win.ini".to_string();
        assert!(store.sound_path(&s).starts_with(dir.join("sounds")));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn corrupt_library_is_preserved_not_overwritten() {
        let dir = std::env::temp_dir().join(format!("pb-lib-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("library.json"), "{ not json").unwrap();
        let store = LibraryStore::load(&dir);
        assert!(store.get().sounds.is_empty());
        assert!(dir.join("library.json.corrupt").is_file());
        std::fs::remove_dir_all(&dir).ok();
    }
}
