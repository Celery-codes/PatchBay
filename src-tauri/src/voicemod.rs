//! Finds soundboard audio cached on disk by Voicemod so users can migrate an
//! existing library. Voicemod V3 keeps sound names in its cloud account, not
//! on disk, so sounds without a readable name are imported as
//! "Voicemod clip <date>".

use std::path::PathBuf;

const AUDIO_EXTS: [&str; 7] = ["mp3", "wav", "ogg", "m4a", "flac", "opus", "webm"];

/// Voicemod V3 stores its soundboard cache whole-file XOR'd with this
/// repeating key. Underneath is ordinary Ogg Vorbis/Opus. The files look like
/// `.ogg` on disk but nothing can decode them until this is undone.
const VOICEMOD_XOR_KEY: &[u8] = b"237fdkjsfhd4zxufchyptytsa";

/// Container magic numbers that mean "already real audio, do not touch".
pub fn has_audio_magic(a: &[u8]) -> bool {
    if a.len() < 12 {
        return false;
    }
    a.starts_with(b"OggS")
        || a.starts_with(b"RIFF")
        || a.starts_with(b"fLaC")
        || a.starts_with(b"ID3")
        || (a[0] == 0xff && (a[1] & 0xe0) == 0xe0) // MPEG audio sync
        || a.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]) // EBML (WebM)
        || &a[4..8] == b"ftyp" // MP4 / M4A
}

/// De-obfuscated bytes if `buf` is a Voicemod-obfuscated file, otherwise None
/// (already real audio, or unrecognised either way). Detection is by magic
/// number, not file name, so it is safe to run on any import.
pub fn deobfuscate(buf: &[u8]) -> Option<Vec<u8>> {
    if has_audio_magic(buf) {
        return None;
    }
    let head: Vec<u8> = buf.iter().take(12).enumerate().map(|(i, b)| b ^ key_at(i)).collect();
    if !has_audio_magic(&head) {
        return None;
    }
    Some(buf.iter().enumerate().map(|(i, b)| b ^ key_at(i)).collect())
}

fn key_at(i: usize) -> u8 {
    VOICEMOD_XOR_KEY[i % VOICEMOD_XOR_KEY.len()]
}

pub struct VoicemodFile {
    pub path: PathBuf,
    /// Human-readable name when the file name carries one.
    pub name: Option<String>,
    pub modified: Option<std::time::SystemTime>,
}

/// V3 cache names carry no human name: "<13-digit ms>-<uuid>-<13-digit ms>"
/// or a 64-character content hash.
fn is_opaque_name(base: &str) -> bool {
    let hex = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_hexdigit());
    let digits = |s: &str| s.len() == 13 && s.bytes().all(|b| b.is_ascii_digit());
    if base.len() == 64 && hex(base) {
        return true;
    }
    let parts: Vec<&str> = base.split('-').collect();
    parts.len() == 7
        && digits(parts[0])
        && digits(parts[6])
        && parts[1].len() == 8
        && parts[2].len() == 4
        && parts[3].len() == 4
        && parts[4].len() == 4
        && parts[5].len() == 12
        && parts[1..6].iter().all(|p| hex(p))
}

fn candidate_dirs() -> Vec<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    [
        local.as_ref().map(|d| d.join("VoicemodV3").join("cache")),
        roaming.as_ref().map(|d| d.join("VoicemodDesktop").join("sounds")),
        local.as_ref().map(|d| d.join("VoicemodDesktop").join("sounds")),
    ]
    .into_iter()
    .flatten()
    .filter(|d| d.is_dir())
    .collect()
}

pub fn scan() -> Vec<VoicemodFile> {
    let mut out = Vec::new();
    for dir in candidate_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase) else {
                continue;
            };
            if !AUDIO_EXTS.contains(&ext.as_str()) {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            // Skip UI blips and other non-clip debris.
            if !meta.is_file() || meta.len() < 4096 {
                continue;
            }
            let base = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string();
            out.push(VoicemodFile {
                name: (!is_opaque_name(&base)).then_some(base),
                modified: meta.modified().ok(),
                path,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obfuscated_ogg_round_trips_and_real_audio_is_left_alone() {
        let mut real = b"OggS\x00\x02\x00\x00\x00\x00\x00\x00\x00\x00vorbis-payload".to_vec();
        real.extend(std::iter::repeat(7u8).take(100));
        assert!(deobfuscate(&real).is_none(), "real audio must not be touched");

        let obfuscated: Vec<u8> = real.iter().enumerate().map(|(i, b)| b ^ key_at(i)).collect();
        assert_eq!(&obfuscated[..4], b"}TP5", "OggS XORs to the known on-disk signature");
        assert_eq!(deobfuscate(&obfuscated).as_deref(), Some(&real[..]));

        assert!(deobfuscate(&[1u8; 64]).is_none(), "unknown data is not 'decoded' into garbage");
    }

    #[test]
    fn opaque_cache_names_are_detected() {
        assert!(is_opaque_name("1718000000000-0a1b2c3d-1111-2222-3333-0123456789ab-1718000000001"));
        assert!(is_opaque_name(&"ab".repeat(32)));
        assert!(!is_opaque_name("airhorn"));
        assert!(!is_opaque_name("my-cool-sound-2"));
    }
}
