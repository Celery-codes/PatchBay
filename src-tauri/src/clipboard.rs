//! Put a file on the Windows clipboard the way Explorer's "Copy" does, so it
//! can be pasted straight into a chat as an upload.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::Duration;

use windows::Win32::Foundation::{GlobalFree, HANDLE};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

/// Clipboard format for a list of files.
const CF_HDROP: u32 = 15;

pub fn copy_file(path: &Path) -> Result<(), String> {
    const FAILED: &str = "Couldn't copy to the clipboard. Use Save file instead.";
    let payload = drop_list(path);
    // SAFETY: the block is allocated to hold `payload`, is filled while
    // locked, and is freed here unless the clipboard takes ownership of it.
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, payload.len()).map_err(|_| FAILED)?;
        let ptr = GlobalLock(mem) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(mem));
            return Err(FAILED.to_string());
        }
        std::ptr::copy_nonoverlapping(payload.as_ptr(), ptr, payload.len());
        let _ = GlobalUnlock(mem);

        // Another program may hold the clipboard for a moment.
        let mut opened = false;
        for _ in 0..10 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        if !opened {
            let _ = GlobalFree(Some(mem));
            return Err(FAILED.to_string());
        }
        let set = EmptyClipboard().and_then(|_| SetClipboardData(CF_HDROP, Some(HANDLE(mem.0))));
        let _ = CloseClipboard();
        if set.is_err() {
            let _ = GlobalFree(Some(mem));
            return Err(FAILED.to_string());
        }
    }
    Ok(())
}

/// A `DROPFILES` block naming one file: a 20-byte header (offset of the list,
/// drop point, non-client flag, wide-character flag) and then the path as a
/// double-null-terminated UTF-16 list.
fn drop_list(path: &Path) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&20u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 12]);
    out.extend_from_slice(&1u32.to_le_bytes());
    for unit in path.as_os_str().encode_wide().chain([0, 0]) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_list_has_the_header_and_a_double_null_terminated_path() {
        let block = drop_list(Path::new("C:\\a.b"));
        assert_eq!(&block[..4], &20u32.to_le_bytes());
        assert_eq!(&block[16..20], &1u32.to_le_bytes(), "wide characters");
        let text: Vec<u16> = block[20..].chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        assert_eq!(text, "C:\\a.b\0\0".encode_utf16().collect::<Vec<_>>());
    }

    /// Replaces whatever is on the clipboard, so it only runs when asked for:
    /// `cargo test clipboard -- --ignored`.
    #[test]
    #[ignore]
    fn a_real_file_lands_on_the_clipboard() {
        let path = std::env::temp_dir().join("patchbay-clipboard-test.pbsounds");
        std::fs::write(&path, b"x").unwrap();
        copy_file(&path).unwrap();
    }
}
