//! Sound packs: one or more soundboard sounds in a single `.pbsounds` file
//! that a friend can drop into PatchBay.
//!
//! A pack is a zip holding `pack.json` and one audio file per sound. It says
//! how each pad looks and plays (name, icon, colour, volume, mode) and never
//! carries hotkeys. A pack comes from someone else, so nothing in it is
//! trusted: text is cleaned, numbers are forced into range, sizes are capped,
//! and names inside the archive are never used as paths on disk.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const EXTENSION: &str = "pbsounds";
const MANIFEST: &str = "pack.json";
const FORMAT_VERSION: u32 = 1;
const MAX_SOUNDS: usize = 500;
const MAX_NAME_CHARS: usize = 60;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// Unpacked size limits, so a small hostile file cannot fill memory or disk.
const MAX_SOUND_BYTES: u64 = 96 * 1024 * 1024;
const MAX_PACK_BYTES: u64 = 768 * 1024 * 1024;
/// Audio containers a pack may name; anything else is probed by content.
const AUDIO_EXTENSIONS: [&str; 10] = ["wav", "ogg", "mp3", "flac", "m4a", "aac", "opus", "webm", "mp4", "mkv"];

const NOT_A_PACK: &str = "That isn't a PatchBay sound pack.";

#[derive(Serialize, Deserialize)]
struct Manifest {
    /// Format version; also what marks the file as a PatchBay sound pack.
    #[serde(rename = "patchbaySounds")]
    version: u32,
    #[serde(default)]
    name: String,
    sounds: Vec<PackSound>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PackSound {
    /// Id the sound had where it was first shared from, so importing the same
    /// sound twice can be noticed. Empty when unknown.
    pub id: String,
    pub name: String,
    /// Name of the audio entry inside the pack.
    pub file: String,
    /// Folder to put the sound in; None means wherever the importer chooses.
    pub folder: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub volume: f32,
    pub mode: String,
    /// Crop, only present when the audio in the pack is not already cropped.
    pub trim_start_sec: Option<f64>,
    pub trim_end_sec: Option<f64>,
}

impl PackSound {
    /// Force every field into a shape the library accepts.
    fn sanitized(self) -> Self {
        let trim = |t: Option<f64>| t.filter(|v| v.is_finite() && *v >= 0.0);
        Self {
            id: if !self.id.is_empty()
                && self.id.len() <= 64
                && self.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            {
                self.id
            } else {
                String::new()
            },
            name: clean_text(&self.name, MAX_NAME_CHARS).unwrap_or_else(|| "Sound".to_string()),
            file: self.file,
            folder: self.folder.and_then(|f| clean_text(&f, 40)),
            color: self.color.filter(|c| {
                c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|h| h.is_ascii_hexdigit())
            }),
            icon: self.icon.and_then(|i| clean_text(&i, 8)),
            volume: if self.volume.is_finite() { self.volume.clamp(0.0, 4.0) } else { 1.0 },
            mode: match self.mode.as_str() {
                "loop" | "hold" => self.mode,
                _ => "oneshot".to_string(),
            },
            trim_start_sec: trim(self.trim_start_sec),
            trim_end_sec: trim(self.trim_end_sec),
        }
    }

    /// Extension of the audio entry, if it is one PatchBay knows.
    pub fn extension(&self) -> &str {
        let ext = self.file.rsplit('.').next().unwrap_or("");
        AUDIO_EXTENSIONS.iter().find(|known| known.eq_ignore_ascii_case(ext)).copied().unwrap_or("")
    }
}

/// Printable, trimmed and at most `max` characters; None when nothing is left.
fn clean_text(text: &str, max: usize) -> Option<String> {
    let cleaned = text.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string();
    (!cleaned.is_empty()).then_some(cleaned)
}

pub fn is_pack(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

/// A file name for a pack called `name`: this is what the friend sees.
pub fn file_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { '_' })
        .take(MAX_NAME_CHARS)
        .collect();
    let safe = safe.trim();
    format!("{}.{EXTENSION}", if safe.is_empty() { "Sounds" } else { safe })
}

// ── Writing ─────────────────────────────────────────────────────────────────

pub struct PackWriter {
    zip: ZipWriter<File>,
    name: String,
    sounds: Vec<PackSound>,
}

impl PackWriter {
    pub fn create(dest: &Path, name: &str) -> Result<Self, String> {
        let file = File::create(dest).map_err(|e| format!("Couldn't write the file: {e}"))?;
        Ok(Self {
            zip: ZipWriter::new(file),
            name: clean_text(name, MAX_NAME_CHARS).unwrap_or_else(|| "Sounds".to_string()),
            sounds: Vec::new(),
        })
    }

    pub fn len(&self) -> usize {
        self.sounds.len()
    }

    pub fn is_full(&self) -> bool {
        self.sounds.len() >= MAX_SOUNDS
    }

    /// Add one sound; `extension` says what kind of audio `audio` holds.
    pub fn add(&mut self, sound: PackSound, extension: &str, audio: &[u8]) -> Result<(), String> {
        let mut sound = sound.sanitized();
        sound.file = format!("{}.{extension}", self.sounds.len() + 1);
        // WAV shrinks a little; everything else is compressed already.
        let method = if extension == "wav" { CompressionMethod::Deflated } else { CompressionMethod::Stored };
        let options = SimpleFileOptions::default().compression_method(method);
        self.zip
            .start_file(sound.file.as_str(), options)
            .and_then(|_| self.zip.write_all(audio).map_err(Into::into))
            .map_err(|e| format!("Couldn't write the file: {e}"))?;
        self.sounds.push(sound);
        Ok(())
    }

    pub fn finish(mut self) -> Result<(), String> {
        let manifest = Manifest { version: FORMAT_VERSION, name: self.name, sounds: self.sounds };
        let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
        self.zip
            .start_file(MANIFEST, SimpleFileOptions::default())
            .and_then(|_| self.zip.write_all(&json).map_err(Into::into))
            .and_then(|_| self.zip.finish().map(|_| ()))
            .map_err(|e| format!("Couldn't write the file: {e}"))
    }
}

// ── Reading ─────────────────────────────────────────────────────────────────

pub struct Pack {
    pub name: String,
    pub sounds: Vec<PackSound>,
    archive: ZipArchive<File>,
    /// Audio bytes handed out so far, counted against `MAX_PACK_BYTES`.
    unpacked: u64,
}

impl Pack {
    pub fn open(path: &Path) -> Result<Self, String> {
        let file = File::open(path).map_err(|e| format!("Couldn't open the sound pack: {e}"))?;
        let mut archive = ZipArchive::new(file).map_err(|_| NOT_A_PACK)?;
        let json = read_entry(&mut archive, MANIFEST, MAX_MANIFEST_BYTES).map_err(|_| NOT_A_PACK)?;
        let manifest: Manifest = serde_json::from_slice(&json).map_err(|_| NOT_A_PACK)?;
        if manifest.version == 0 {
            return Err(NOT_A_PACK.to_string());
        }
        if manifest.version > FORMAT_VERSION {
            return Err("This sound pack was made with a newer version of PatchBay. Update PatchBay to open it.".to_string());
        }
        if manifest.sounds.len() > MAX_SOUNDS {
            return Err(format!("A sound pack can hold up to {MAX_SOUNDS} sounds."));
        }
        Ok(Self {
            name: clean_text(&manifest.name, MAX_NAME_CHARS).unwrap_or_else(|| "Sounds".to_string()),
            sounds: manifest.sounds.into_iter().map(PackSound::sanitized).collect(),
            archive,
            unpacked: 0,
        })
    }

    /// The audio of one of this pack's sounds.
    pub fn audio(&mut self, sound: &PackSound) -> Result<Vec<u8>, String> {
        let limit = MAX_SOUND_BYTES.min(MAX_PACK_BYTES.saturating_sub(self.unpacked));
        let bytes = read_entry(&mut self.archive, &sound.file, limit)?;
        self.unpacked += bytes.len() as u64;
        Ok(bytes)
    }
}

/// Read one entry into memory, refusing anything over `limit` bytes whatever
/// the archive claims about its size.
fn read_entry(archive: &mut ZipArchive<File>, name: &str, limit: u64) -> Result<Vec<u8>, String> {
    let entry = archive.by_name(name).map_err(|_| "missing from the pack".to_string())?;
    if entry.size() > limit {
        return Err("too large".to_string());
    }
    let mut bytes = Vec::with_capacity(entry.size() as usize);
    entry.take(limit + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err("too large".to_string());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_file(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pb-pack-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn raw_pack(manifest: &str, entries: &[(&str, &[u8])]) -> std::path::PathBuf {
        let path = temp_file("raw.pbsounds");
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        zip.start_file(MANIFEST, SimpleFileOptions::default()).unwrap();
        zip.write_all(manifest.as_bytes()).unwrap();
        for (name, bytes) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        path
    }

    #[test]
    fn a_pack_round_trips_its_sounds_and_audio() {
        let path = temp_file("Memes.pbsounds");
        let mut writer = PackWriter::create(&path, "  Memes ").unwrap();
        let horn = PackSound {
            id: "abc-123".into(),
            name: "Air horn".into(),
            folder: Some("Memes".into()),
            color: Some("#f87171".into()),
            icon: Some("📣".into()),
            volume: 0.8,
            mode: "hold".into(),
            ..Default::default()
        };
        writer.add(horn.clone(), "ogg", b"OggS-horn").unwrap();
        writer.add(PackSound { name: "Boop".into(), volume: 1.0, ..Default::default() }, "wav", &[7u8; 5000]).unwrap();
        assert_eq!(writer.len(), 2);
        writer.finish().unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() < 5000, "wav audio is compressed");

        let mut pack = Pack::open(&path).unwrap();
        assert_eq!(pack.name, "Memes");
        assert_eq!(pack.sounds[0], PackSound { file: "1.ogg".into(), ..horn });
        assert_eq!((pack.sounds[1].mode.as_str(), pack.sounds[1].extension()), ("oneshot", "wav"));
        let sounds = pack.sounds.clone();
        assert_eq!(pack.audio(&sounds[0]).unwrap(), b"OggS-horn");
        assert_eq!(pack.audio(&sounds[1]).unwrap(), vec![7u8; 5000]);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn hostile_manifest_values_are_made_safe() {
        let manifest = format!(
            r##"{{"patchbaySounds":1,"name":"x","sounds":[{{
                "id":"../../etc","name":"{}\u0007","file":"..\\..\\evil.exe",
                "folder":"  ","color":"red;background:url(http://x)","icon":"aaaaaaaaaaaaaaaa",
                "volume":9000,"mode":"explode","trimStartSec":-4,"hotkey":"Control+1","unknown":true
            }}]}}"##,
            "A".repeat(300)
        );
        let path = raw_pack(&manifest, &[]);
        let mut pack = Pack::open(&path).unwrap();
        let s = pack.sounds[0].clone();
        assert_eq!(s.id, "");
        assert_eq!(s.name.chars().count(), MAX_NAME_CHARS);
        assert_eq!((s.folder.clone(), s.color.clone(), s.trim_start_sec), (None, None, None));
        assert_eq!(s.icon.as_deref(), Some("aaaaaaaa"));
        assert_eq!((s.volume, s.mode.as_str()), (4.0, "oneshot"));
        assert_eq!(s.extension(), "", "an unknown extension is never passed on");
        assert!(pack.audio(&s).is_err(), "an entry that is not in the pack");
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn foreign_newer_and_oversized_files_are_rejected() {
        let not_zip = temp_file("a.pbsounds");
        std::fs::write(&not_zip, b"hello").unwrap();
        assert_eq!(Pack::open(&not_zip).err().unwrap(), NOT_A_PACK);

        for manifest in ["{}", "[1]", r#"{"patchbaySounds":0,"sounds":[]}"#, r#"{"name":"x","sounds":[]}"#] {
            let path = raw_pack(manifest, &[]);
            assert_eq!(Pack::open(&path).err().unwrap(), NOT_A_PACK, "{manifest}");
        }
        let newer = raw_pack(r#"{"patchbaySounds":2,"sounds":[]}"#, &[]);
        assert!(Pack::open(&newer).err().unwrap().contains("newer"));

        let many = format!(
            r#"{{"patchbaySounds":1,"sounds":[{}]}}"#,
            vec![r#"{"name":"a","file":"1.wav"}"#; MAX_SOUNDS + 1].join(",")
        );
        assert!(Pack::open(&raw_pack(&many, &[])).is_err());

        // The size cap holds for what is actually read, not what is declared.
        let path = raw_pack(r#"{"patchbaySounds":1,"sounds":[{"name":"a","file":"1.wav"}]}"#, &[("1.wav", &[0u8; 64])]);
        let file = File::open(&path).unwrap();
        let mut archive = ZipArchive::new(file).unwrap();
        assert!(read_entry(&mut archive, "1.wav", 63).is_err());
        assert_eq!(read_entry(&mut archive, "1.wav", 64).unwrap().len(), 64);
    }

    #[test]
    fn pack_file_names_are_safe_to_save() {
        assert_eq!(file_name("Memes"), "Memes.pbsounds");
        assert_eq!(file_name("a/b\\c:d?"), "a_b_c_d_.pbsounds");
        assert_eq!(file_name("  "), "Sounds.pbsounds");
        assert!(is_pack(Path::new("C:\\x\\Memes.PBSOUNDS")) && !is_pack(Path::new("a.wav")));
    }
}
