//! The user's voices: custom voices made in the editor or imported, the
//! hotkey bound to each voice, and the share format.
//!
//! A shared voice is a small JSON document (or the same thing as a one-line
//! paste code). It holds a name and effect settings only, never code, and
//! every number is forced into range on import, so a voice from a stranger
//! cannot do anything but sound bad.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::audio::voice::{self, VoiceParams};

const FILE: &str = "voices.json";
const MAX_CUSTOM: usize = 200;
const MAX_NAME_CHARS: usize = 40;
/// A real voice is well under 1 KB; anything much larger is not one.
const MAX_SHARED_BYTES: usize = 16 * 1024;
const CODE_PREFIX: &str = "PBV1:";
const FORMAT_VERSION: u32 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct CustomVoice {
    pub id: String,
    pub name: String,
    pub params: VoiceParams,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
struct VoiceFile {
    custom: Vec<CustomVoice>,
    /// Voice id (built-in or custom) → hotkey.
    hotkeys: BTreeMap<String, String>,
}

/// A voice as the UI lists it.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VoiceInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Delay this voice adds to the mic.
    pub delay_ms: u32,
    pub params: VoiceParams,
    pub builtin: bool,
    pub hotkey: Option<String>,
}

pub struct VoiceStore {
    path: PathBuf,
    data: Mutex<VoiceFile>,
}

impl VoiceStore {
    pub fn load(data_dir: &Path) -> Self {
        let path = data_dir.join(FILE);
        let mut data: VoiceFile = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        // The file is hand-editable: never trust what it holds.
        for v in data.custom.iter_mut() {
            v.name = clean_name(&v.name);
            v.params = v.params.sanitized();
        }
        data.custom.truncate(MAX_CUSTOM);
        Self { path, data: Mutex::new(data) }
    }

    fn save(&self, data: &VoiceFile) {
        let Ok(text) = serde_json::to_string_pretty(data) else { return };
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, &self.path);
        }
    }

    /// Built-in voices first, then the user's own in the order they were made.
    pub fn list(&self) -> Vec<VoiceInfo> {
        let data = self.data.lock();
        let builtin = voice::builtin_voices().into_iter().map(|v| VoiceInfo {
            id: v.id.to_string(),
            name: v.name.to_string(),
            description: v.description.to_string(),
            delay_ms: v.delay_ms,
            params: v.params,
            builtin: true,
            hotkey: None,
        });
        let custom = data.custom.iter().map(|v| VoiceInfo {
            id: v.id.clone(),
            name: v.name.clone(),
            description: "Custom voice".to_string(),
            delay_ms: voice::delay_ms(&v.params),
            params: v.params,
            builtin: false,
            hotkey: None,
        });
        builtin
            .chain(custom)
            .map(|mut v| {
                v.hotkey = data.hotkeys.get(&v.id).cloned();
                v
            })
            .collect()
    }

    /// Effect settings for a voice id, built-in or custom.
    pub fn resolve(&self, id: &str) -> Option<VoiceParams> {
        voice::builtin(id)
            .or_else(|| self.data.lock().custom.iter().find(|v| v.id == id).map(|v| v.params))
    }

    /// (hotkey, voice id) for every bound voice that still exists.
    pub fn hotkeys(&self) -> Vec<(String, String)> {
        self.list().into_iter().filter_map(|v| v.hotkey.map(|h| (h, v.id))).collect()
    }

    /// Create a custom voice (`id` None) or update an existing one. Built-in
    /// voices cannot be overwritten. Returns the voice's id.
    pub fn upsert(&self, id: Option<&str>, name: &str, params: VoiceParams) -> Result<String, String> {
        let mut data = self.data.lock();
        let (name, params) = (clean_name(name), params.sanitized());
        let id = match id {
            Some(id) => {
                let existing = data
                    .custom
                    .iter_mut()
                    .find(|v| v.id == id)
                    .ok_or("That voice no longer exists.")?;
                existing.name = name;
                existing.params = params;
                id.to_string()
            }
            None => {
                if data.custom.len() >= MAX_CUSTOM {
                    return Err(format!("You can keep up to {MAX_CUSTOM} custom voices."));
                }
                let id = format!("custom-{}", uuid::Uuid::new_v4());
                data.custom.push(CustomVoice { id: id.clone(), name, params });
                id
            }
        };
        self.save(&data);
        Ok(id)
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        let mut data = self.data.lock();
        let before = data.custom.len();
        data.custom.retain(|v| v.id != id);
        if data.custom.len() == before {
            return Err("Only custom voices can be deleted.".to_string());
        }
        data.hotkeys.remove(id);
        self.save(&data);
        Ok(())
    }

    pub fn set_hotkey(&self, id: &str, hotkey: Option<&str>) -> Result<(), String> {
        if self.resolve(id).is_none() {
            return Err("That voice no longer exists.".to_string());
        }
        let mut data = self.data.lock();
        match hotkey.map(str::trim).filter(|h| !h.is_empty()) {
            Some(h) => {
                data.hotkeys.insert(id.to_string(), h.to_string());
            }
            None => {
                data.hotkeys.remove(id);
            }
        }
        self.save(&data);
        Ok(())
    }
}

/// Printable, trimmed, at most 40 characters, never empty.
fn clean_name(name: &str) -> String {
    let cleaned: String =
        name.chars().filter(|c| !c.is_control()).take(MAX_NAME_CHARS).collect::<String>().trim().to_string();
    if cleaned.is_empty() {
        "Voice".to_string()
    } else {
        cleaned
    }
}

// ── Sharing ─────────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize)]
struct SharedVoice {
    /// Format version; also what marks the document as a PatchBay voice.
    #[serde(rename = "patchbayVoice")]
    version: u32,
    name: String,
    params: VoiceParams,
}

/// The voice as a readable JSON document, for a `.pbvoice` file.
pub fn to_file_text(name: &str, params: &VoiceParams) -> String {
    let shared = SharedVoice { version: FORMAT_VERSION, name: clean_name(name), params: params.sanitized() };
    serde_json::to_string_pretty(&shared).unwrap_or_default()
}

/// The voice as a one-line code that survives being pasted into a chat.
pub fn to_code(name: &str, params: &VoiceParams) -> String {
    let shared = SharedVoice { version: FORMAT_VERSION, name: clean_name(name), params: params.sanitized() };
    let json = serde_json::to_string(&shared).unwrap_or_default();
    format!("{CODE_PREFIX}{}", base64_encode(json.as_bytes()))
}

/// Read a shared voice from a paste code or from a `.pbvoice` file's text.
pub fn parse_shared(text: &str) -> Result<(String, VoiceParams), String> {
    const NOT_A_VOICE: &str = "That isn't a PatchBay voice.";
    let text = text.trim().trim_start_matches('\u{feff}');
    if text.is_empty() || text.len() > MAX_SHARED_BYTES {
        return Err(NOT_A_VOICE.to_string());
    }
    let json = match text.strip_prefix(CODE_PREFIX) {
        Some(code) => {
            let bytes = base64_decode(code.trim()).ok_or(NOT_A_VOICE)?;
            String::from_utf8(bytes).map_err(|_| NOT_A_VOICE)?
        }
        None => text.to_string(),
    };
    let shared: SharedVoice = serde_json::from_str(&json).map_err(|_| NOT_A_VOICE)?;
    if shared.version == 0 || shared.version > FORMAT_VERSION {
        return Err("This voice was made with a newer version of PatchBay.".to_string());
    }
    Ok((clean_name(&shared.name), shared.params.sanitized()))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// URL-safe base64 without padding: nothing in it gets mangled by chat apps.
fn base64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (chunk[0] as u32) << 16
            | (*chunk.get(1).unwrap_or(&0) as u32) << 8
            | *chunk.get(2).unwrap_or(&0) as u32;
        for i in 0..=chunk.len() {
            out.push(B64[(n >> (18 - 6 * i)) as usize & 63] as char);
        }
    }
    out
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'=' => continue, // padding from other encoders
            b'+' => 62,       // and the standard alphabet
            b'/' => 63,
            _ => B64.iter().position(|b| *b == c)? as u32,
        };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pb-voices-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn base64_round_trips_every_length() {
        for len in 0..40usize {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(base64_decode(&base64_encode(&bytes)).unwrap(), bytes, "length {len}");
        }
        assert_eq!(base64_decode("aGk="), Some(b"hi".to_vec()), "padded input is accepted");
        assert_eq!(base64_decode("not base64!"), None);
    }

    #[test]
    fn a_voice_survives_sharing_as_a_code_and_as_a_file() {
        let params = VoiceParams { pitch: -4.0, reverb_mix: 0.3, robot_hz: 90.0, ..Default::default() };
        let code = to_code("  Big Boss  ", &params);
        assert!(code.starts_with("PBV1:") && !code.contains(char::is_whitespace));
        assert_eq!(parse_shared(&code).unwrap(), ("Big Boss".to_string(), params));
        // Chat apps add whitespace and newlines around a pasted code.
        assert_eq!(parse_shared(&format!("\n  {code}\r\n")).unwrap().1, params);
        assert_eq!(parse_shared(&to_file_text("Big Boss", &params)).unwrap(), ("Big Boss".to_string(), params));
    }

    #[test]
    fn hostile_or_foreign_input_is_rejected_or_made_safe() {
        for junk in ["", "hello", "PBV1:", "PBV1:!!!!", "{}", r#"{"name":"x","params":{}}"#, "[1,2,3]"] {
            assert!(parse_shared(junk).is_err(), "{junk:?} is not a voice");
        }
        assert!(parse_shared(&"x".repeat(MAX_SHARED_BYTES + 1)).is_err(), "oversized input");
        let newer = r#"{"patchbayVoice":2,"name":"x","params":{}}"#;
        assert!(parse_shared(newer).unwrap_err().contains("newer"));

        // Out-of-range numbers and an abusive name are forced into shape.
        let wild = format!(
            r#"{{"patchbayVoice":1,"name":"{}\u0007","params":{{"echoFeedback":99,"pitch":500,"unknown":1}}}}"#,
            "A".repeat(300)
        );
        let (name, params) = parse_shared(&wild).unwrap();
        assert_eq!(name.chars().count(), MAX_NAME_CHARS);
        assert!(params.echo_feedback < 1.0 && params.pitch == 12.0);
        assert_eq!(params, params.sanitized());
    }

    #[test]
    fn custom_voices_and_hotkeys_persist_and_builtins_are_protected() {
        let dir = temp_dir();
        let store = VoiceStore::load(&dir);
        let builtins = store.list().len();
        assert!(builtins > 0 && store.list().iter().all(|v| v.builtin));

        let params = VoiceParams { pitch: 3.0, ..Default::default() };
        let id = store.upsert(None, "Mine", params).unwrap();
        assert_eq!(store.resolve(&id), Some(params));
        store.upsert(Some(&id), "Mine 2", VoiceParams { pitch: 4.0, ..params }).unwrap();
        store.set_hotkey(&id, Some("Control+Alt+1")).unwrap();
        store.set_hotkey("deep", Some("Control+Alt+2")).unwrap();

        assert!(store.upsert(Some("deep"), "Hacked", params).is_err(), "built-ins cannot be overwritten");
        assert!(store.remove("deep").is_err(), "or deleted");
        assert!(store.set_hotkey("nope", Some("Control+9")).is_err());

        // A fresh load sees everything.
        let again = VoiceStore::load(&dir);
        let mine = again.list().into_iter().find(|v| v.id == id).unwrap();
        assert_eq!((mine.name.as_str(), mine.params.pitch, mine.builtin), ("Mine 2", 4.0, false));
        assert_eq!(mine.hotkey.as_deref(), Some("Control+Alt+1"));
        assert_eq!(again.hotkeys().len(), 2);

        again.set_hotkey("deep", None).unwrap();
        again.remove(&id).unwrap();
        assert_eq!(again.list().len(), builtins);
        assert!(again.hotkeys().is_empty(), "a deleted voice's hotkey goes with it");
        assert!(again.resolve(&id).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_damaged_or_hand_edited_file_never_breaks_startup() {
        let dir = temp_dir();
        std::fs::write(dir.join(FILE), "{ not json").unwrap();
        assert!(VoiceStore::load(&dir).list().iter().all(|v| v.builtin));
        std::fs::write(
            dir.join(FILE),
            r#"{"custom":[{"id":"custom-1","name":"","params":{"echoFeedback":40}}],"hotkeys":{"gone":"Control+1"}}"#,
        )
        .unwrap();
        let store = VoiceStore::load(&dir);
        let v = store.list().into_iter().find(|v| v.id == "custom-1").unwrap();
        assert_eq!(v.name, "Voice");
        assert!(v.params.echo_feedback < 1.0);
        assert!(store.hotkeys().is_empty(), "hotkeys for voices that no longer exist are ignored");
        std::fs::remove_dir_all(&dir).ok();
    }
}
