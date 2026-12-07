//! Getting the VB-CABLE driver installed. The driver is not redistributed
//! with PatchBay: on the user's click it is downloaded from VB-Audio's own
//! site, its code signature is checked, and VB-Audio's installer is started
//! (with a UAC prompt). If anything
//! goes wrong the official download page is opened instead.

use std::path::{Path, PathBuf};

use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

const VBCABLE_PAGE: &str = "https://vb-audio.com/Cable/";
const DOWNLOAD_HOST: &str = "download.vb-audio.com";
const SETUP_NAMES: [&str; 2] = ["VBCABLE_Setup_x64.exe", "VBCABLE_Setup.exe"];

fn find_setup(dir: &Path) -> Option<PathBuf> {
    SETUP_NAMES.iter().map(|n| dir.join(n)).find(|p| p.is_file())
}

/// Newest driver pack linked from the official page.
fn latest_pack_url(page_html: &str) -> Option<String> {
    let marker = "VBCABLE_Driver_Pack";
    let mut best: Option<(u32, String)> = None;
    let mut rest = page_html;
    while let Some(at) = rest.find(marker) {
        let after = &rest[at + marker.len()..];
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if after[digits.len()..].starts_with(".zip") {
            if let Ok(n) = digits.parse::<u32>() {
                if best.as_ref().map(|(b, _)| n > *b).unwrap_or(true) {
                    // Built from scratch: nothing from the page is trusted but the number.
                    best = Some((n, format!("https://{DOWNLOAD_HOST}/Download_CABLE/{marker}{n}.zip")));
                }
            }
        }
        rest = after;
    }
    best.map(|(_, url)| url)
}

fn extract_all(zip_path: &Path, dest: &Path) -> Result<(), String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("bad archive: {e}"))?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("bad archive: {e}"))?;
        // `enclosed_name` rejects absolute paths and anything climbing out with "..".
        let Some(rel) = entry.enclosed_name() else { continue };
        let out = dest.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut f = std::fs::File::create(&out).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut f).map_err(|e| e.to_string())?;
    }
    Ok(())
}

async fn download_installer(http: &reqwest::Client, data_dir: &Path) -> Result<PathBuf, String> {
    let dir = data_dir.join("vbcable");
    if let Some(setup) = find_setup(&dir) {
        return Ok(setup);
    }
    let page = http
        .get(VBCABLE_PAGE)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .text()
        .await
        .map_err(|e| e.to_string())?;
    let url = latest_pack_url(&page).ok_or("no driver download found on the VB-Audio page")?;
    let bytes = http
        .get(&url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let zip_path = dir.join("driver.zip");
    std::fs::write(&zip_path, &bytes).map_err(|e| e.to_string())?;
    let extract_to = dir.clone();
    tauri::async_runtime::spawn_blocking(move || extract_all(&zip_path, &extract_to))
        .await
        .map_err(|e| e.to_string())??;
    find_setup(&dir).ok_or_else(|| "the driver pack did not contain the installer".to_string())
}

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Who must have signed the installer (VB-Audio's code-signing certificate
/// is issued to its owner by name).
fn is_vb_audio_signer(subject: &str) -> bool {
    let subject = subject.to_ascii_uppercase();
    subject.contains("BUREL VINCENT") || subject.contains("VB-AUDIO")
}

/// The file is about to be run with admin rights: require a valid Windows
/// code signature from VB-Audio first. Paths go through the environment, so
/// nothing in them is ever interpreted as script.
fn verify_signature(exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let out = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$s = Get-AuthenticodeSignature -LiteralPath $env:PB_FILE; \"$($s.Status)|$($s.SignerCertificate.Subject)\"",
        ])
        .env("PB_FILE", exe)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("could not check the installer's signature: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (status, subject) = text.trim().split_once('|').unwrap_or((text.trim(), ""));
    if status == "Valid" && is_vb_audio_signer(subject) {
        Ok(())
    } else {
        Err(format!("installer signature not trusted (status: {status}, signer: {subject})"))
    }
}

/// VB-Audio's installer needs admin rights; `-Verb RunAs` raises the UAC prompt.
fn launch_elevated(exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    verify_signature(exe)?;
    std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Start-Process -FilePath $env:PB_FILE -Verb RunAs"])
        .env("PB_FILE", exe)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// Returns "installer" when VB-Audio's installer was started, "browser" when
/// the download page was opened instead.
pub async fn install(
    app: &AppHandle,
    http: &reqwest::Client,
    resource_dir: Option<PathBuf>,
    data_dir: &Path,
) -> &'static str {
    let bundled = resource_dir.and_then(|d| find_setup(&d.join("bin")));
    let setup = match bundled {
        Some(p) => Ok(p),
        None => download_installer(http, data_dir).await,
    };
    let launched = match setup {
        // The signature check starts a process; keep it off the async runtime.
        Ok(exe) => tauri::async_runtime::spawn_blocking(move || launch_elevated(&exe))
            .await
            .unwrap_or_else(|e| Err(e.to_string())),
        Err(e) => Err(e),
    };
    match launched {
        Ok(()) => "installer",
        Err(e) => {
            eprintln!("[vbcable] automatic install unavailable ({e}); opening download page");
            let _ = app.opener().open_url(VBCABLE_PAGE, None::<&str>);
            "browser"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_vb_audio_signed_installers_are_accepted() {
        assert!(is_vb_audio_signer(
            "CN=BUREL VINCENT Entrepreneur individuel, O=BUREL VINCENT Entrepreneur individuel, C=FR"
        ));
        assert!(!is_vb_audio_signer("CN=Some Other Publisher, O=Example Corp, C=US"));
        assert!(!is_vb_audio_signer(""));
        // Unsigned files never pass, whatever they are called.
        let fake = std::env::temp_dir().join(format!("VBCABLE_Setup_x64-{}.exe", uuid::Uuid::new_v4()));
        std::fs::write(&fake, b"MZ not really an installer").unwrap();
        assert!(verify_signature(&fake).is_err());
        std::fs::remove_file(&fake).ok();
    }

    #[test]
    fn picks_the_newest_pack_and_rebuilds_the_url_on_the_official_host() {
        let html = r#"<a href="https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack43.zip">old</a>
            <a href="https://evil.example/VBCABLE_Driver_Pack99x.zip">bad</a>
            <a href="http://evil.example/Download_CABLE/VBCABLE_Driver_Pack46.zip">new</a>"#;
        assert_eq!(
            latest_pack_url(html).as_deref(),
            Some("https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip")
        );
        assert_eq!(latest_pack_url("<html>nothing here</html>"), None);
    }
}
