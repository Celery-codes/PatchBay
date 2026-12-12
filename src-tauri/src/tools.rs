//! Finds, downloads and runs the optional external tools:
//!   ffmpeg/ffprobe — decode formats the built-in decoder can't (Opus, WebM)
//!   yt-dlp         — paste-a-link import
//!   deno           — yt-dlp's JS runtime (needed for YouTube extraction)
//!
//! Tools are looked up next to the app (bundled), then in the data
//! directory's `bin` (auto-downloaded), then on PATH. `ensure_deps` downloads
//! whatever is missing in the background on startup, so a fresh install
//! needs no manual setup.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures_util::StreamExt;
use tauri::{AppHandle, Emitter};

use crate::types::{DepsProgress, ToolStatus};

const YTDLP_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
const DENO_URL: &str =
    "https://github.com/denoland/deno/releases/latest/download/deno-x86_64-pc-windows-msvc.zip";
const FFMPEG_URL: &str = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip";

/// Hide the console window child processes would otherwise flash up.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct Tools {
    bundled_bin: Option<PathBuf>,
    downloaded_bin: PathBuf,
    http: reqwest::Client,
    install_lock: tokio::sync::Mutex<()>,
}

impl Tools {
    pub fn new(resource_dir: Option<PathBuf>, data_dir: &Path, http: reqwest::Client) -> Self {
        let downloaded_bin = data_dir.join("bin");
        let _ = std::fs::create_dir_all(&downloaded_bin);
        Self {
            bundled_bin: resource_dir.map(|d| d.join("bin")),
            downloaded_bin,
            http,
            install_lock: tokio::sync::Mutex::new(()),
        }
    }

    fn find(&self, exe: &str) -> Option<String> {
        for dir in self.bundled_bin.iter().chain(std::iter::once(&self.downloaded_bin)) {
            let p = dir.join(exe);
            if p.is_file() {
                return Some(p.to_string_lossy().into_owned());
            }
        }
        // On PATH: report the bare name and let the OS resolve it.
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path).any(|d| d.join(exe).is_file()).then(|| exe.to_string())
    }

    pub fn status(&self) -> ToolStatus {
        ToolStatus {
            ffmpeg: self.find("ffmpeg.exe"),
            ffprobe: self.find("ffprobe.exe"),
            ytdlp: self.find("yt-dlp.exe"),
            deno: self.find("deno.exe"),
        }
    }

    /// PATH with our bin directories in front, so yt-dlp finds ffprobe and deno.
    fn path_env(&self) -> OsString {
        let mut dirs: Vec<PathBuf> = self.bundled_bin.iter().cloned().collect();
        dirs.push(self.downloaded_bin.clone());
        if let Some(path) = std::env::var_os("PATH") {
            dirs.extend(std::env::split_paths(&path));
        }
        std::env::join_paths(dirs).unwrap_or_default()
    }

    async fn run(&self, exe: &str, args: &[OsString], timeout: Duration) -> Result<(), String> {
        let mut cmd = tokio::process::Command::new(exe);
        cmd.args(args)
            .env("PATH", self.path_env())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .creation_flags(CREATE_NO_WINDOW);
        let child = cmd.spawn().map_err(|e| format!("could not run {exe}: {e}"))?;
        let name = Path::new(exe).file_name().unwrap_or_default().to_string_lossy().into_owned();
        match tokio::time::timeout(timeout, child.wait_with_output()).await {
            Err(_) => Err(format!("{name} timed out")),
            Ok(Err(e)) => Err(format!("{name} failed: {e}")),
            Ok(Ok(out)) if out.status.success() => Ok(()),
            Ok(Ok(out)) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                let tail: String = stderr.chars().rev().take(800).collect::<Vec<_>>().into_iter().rev().collect();
                Err(format!("{name} exited with {}: {}", out.status, tail.trim()))
            }
        }
    }

    /// Convert any audio file to 48 kHz 16-bit stereo WAV with ffmpeg.
    /// `Ok(false)` means ffmpeg is not installed.
    pub async fn convert_to_48k_wav(&self, src: &Path, dest: &Path) -> Result<bool, String> {
        let Some(ffmpeg) = self.status().ffmpeg else { return Ok(false) };
        let args: Vec<OsString> = [
            "-y".into(),
            "-i".into(),
            src.as_os_str().to_owned(),
            "-ar".into(),
            "48000".into(),
            "-ac".into(),
            "2".into(),
            "-sample_fmt".into(),
            "s16".into(),
            dest.as_os_str().to_owned(),
        ]
        .to_vec();
        self.run(&ffmpeg, &args, Duration::from_secs(120)).await?;
        Ok(true)
    }

    /// Compress a WAV to Ogg Vorbis (about a tenth of the size) for sharing.
    /// `Ok(false)` means ffmpeg is not installed.
    pub async fn encode_ogg(&self, src: &Path, dest: &Path) -> Result<bool, String> {
        let Some(ffmpeg) = self.status().ffmpeg else { return Ok(false) };
        let args: Vec<OsString> = [
            "-y".into(),
            "-i".into(),
            src.as_os_str().to_owned(),
            "-vn".into(),
            "-c:a".into(),
            "libvorbis".into(),
            "-q:a".into(),
            "5".into(),
            dest.as_os_str().to_owned(),
        ]
        .to_vec();
        self.run(&ffmpeg, &args, Duration::from_secs(120)).await?;
        Ok(true)
    }

    /// Download audio from a link the user has rights to, into `dest_dir`.
    /// Returns the file that landed (its extension depends on the source and
    /// on whether ffmpeg is available).
    pub async fn download_audio(&self, url: &str, dest_dir: &Path, id: &str) -> Result<PathBuf, String> {
        let parsed = reqwest::Url::parse(url).map_err(|_| "That doesn't look like a link.".to_string())?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err("Only http and https links can be imported.".to_string());
        }
        let tools = self.status();
        let Some(ytdlp) = tools.ytdlp else {
            return Err(
                "yt-dlp is not installed yet. Check Settings → Import tools, or restart the app to retry the automatic download."
                    .to_string(),
            );
        };
        let mut args: Vec<OsString> = vec!["--no-playlist".into(), "-x".into(), "-o".into()];
        args.push(dest_dir.join(format!("{id}.%(ext)s")).into_os_string());
        if let Some(deno) = tools.deno.filter(|d| d.contains('\\')) {
            args.push("--js-runtimes".into());
            args.push(format!("deno:{deno}").into());
        }
        if let Some(ffmpeg) = tools.ffmpeg {
            args.extend(["--audio-format".into(), "wav".into()]);
            args.extend(["--postprocessor-args".into(), "ffmpeg:-ar 48000 -ac 2".into()]);
            if let Some(dir) = Path::new(&ffmpeg).parent().filter(|_| ffmpeg.contains('\\')) {
                args.push("--ffmpeg-location".into());
                args.push(dir.as_os_str().to_owned());
            }
        }
        // "--" ends option parsing: the link can never be read as a flag.
        args.push("--".into());
        args.push(parsed.as_str().into());
        self.run(&ytdlp, &args, Duration::from_secs(300)).await?;

        let prefix = format!("{id}.");
        std::fs::read_dir(dest_dir)
            .map_err(|e| e.to_string())?
            .filter_map(|e| e.ok())
            .find(|e| e.file_name().to_string_lossy().starts_with(&prefix))
            .map(|e| e.path())
            .ok_or_else(|| "Download finished but no output file was found.".to_string())
    }

    async fn download(&self, app: &AppHandle, url: &str, dest: &Path, tool: &str) -> Result<(), String> {
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("download failed: {e}"))?;
        let total = resp.content_length().unwrap_or(0);
        let mut file = tokio::fs::File::create(dest).await.map_err(|e| e.to_string())?;
        let mut stream = resp.bytes_stream();
        let (mut received, mut last_sent) = (0u64, 0u64);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("download interrupted: {e}"))?;
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await.map_err(|e| e.to_string())?;
            received += chunk.len() as u64;
            // Whole-percent steps only, so progress events stay cheap.
            if total > 0 && received - last_sent > total / 100 {
                last_sent = received;
                progress(app, tool, "downloading", Some(received as f64 / total as f64), None);
            }
        }
        tokio::io::AsyncWriteExt::flush(&mut file).await.map_err(|e| e.to_string())
    }

    /// Download any missing tools. Safe to call repeatedly; one pass at a time.
    pub async fn ensure_deps(&self, app: &AppHandle) -> ToolStatus {
        let _guard = self.install_lock.lock().await;
        let status = self.status();
        let mut jobs: Vec<&str> = Vec::new();
        if status.ytdlp.is_none() {
            jobs.push("yt-dlp");
        }
        if status.deno.is_none() {
            jobs.push("deno");
        }
        if status.ffmpeg.is_none() || status.ffprobe.is_none() {
            jobs.push("ffmpeg");
        }
        if jobs.is_empty() {
            return status;
        }

        let staging = std::env::temp_dir().join(format!("patchbay-deps-{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&staging);
        for tool in jobs {
            progress(app, tool, "downloading", Some(0.0), None);
            let result = match tool {
                "yt-dlp" => self.install_ytdlp(app, &staging).await,
                "deno" => self.install_zip(app, &staging, tool, DENO_URL, &["deno.exe"]).await,
                _ => self.install_zip(app, &staging, tool, FFMPEG_URL, &["ffmpeg.exe", "ffprobe.exe"]).await,
            };
            match result {
                Ok(()) => progress(app, tool, "done", Some(1.0), None),
                Err(e) => {
                    eprintln!("[tools] failed to install {tool}: {e}");
                    progress(app, tool, "error", None, Some(e));
                }
            }
        }
        let _ = std::fs::remove_dir_all(&staging);
        progress(app, "all", "done", Some(1.0), None);
        self.status()
    }

    async fn install_ytdlp(&self, app: &AppHandle, staging: &Path) -> Result<(), String> {
        let part = staging.join("yt-dlp.exe");
        self.download(app, YTDLP_URL, &part, "yt-dlp").await?;
        std::fs::copy(&part, self.downloaded_bin.join("yt-dlp.exe")).map_err(|e| e.to_string())?;
        Ok(())
    }

    async fn install_zip(
        &self,
        app: &AppHandle,
        staging: &Path,
        tool: &str,
        url: &str,
        exes: &'static [&'static str],
    ) -> Result<(), String> {
        let zip_path = staging.join(format!("{tool}.zip"));
        self.download(app, url, &zip_path, tool).await?;
        progress(app, tool, "installing", None, None);
        let dest = self.downloaded_bin.clone();
        tauri::async_runtime::spawn_blocking(move || extract_exes(&zip_path, &dest, exes))
            .await
            .map_err(|e| e.to_string())?
    }
}

/// Pull the named executables out of a zip, wherever they sit inside it.
fn extract_exes(zip_path: &Path, dest: &Path, exes: &[&str]) -> Result<(), String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("bad archive: {e}"))?;
    let mut found = vec![false; exes.len()];
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| format!("bad archive: {e}"))?;
        if !entry.is_file() {
            continue;
        }
        let name = entry.name().rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
        let Some(idx) = exes.iter().position(|e| *e == name) else { continue };
        // Written to a fixed name in our own folder: archive paths are never trusted.
        let part = dest.join(format!("{}.part", exes[idx]));
        let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        drop(out);
        std::fs::rename(&part, dest.join(exes[idx])).map_err(|e| e.to_string())?;
        found[idx] = true;
    }
    match found.iter().position(|f| !f) {
        Some(i) => Err(format!("{} not found in downloaded archive", exes[i])),
        None => Ok(()),
    }
}

fn progress(app: &AppHandle, tool: &str, phase: &str, percent: Option<f64>, error: Option<String>) {
    let _ = app.emit(
        "deps:progress",
        DepsProgress { tool: tool.to_string(), phase: phase.to_string(), percent, error },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn extracts_named_exes_from_nested_folders_and_ignores_the_rest() {
        let dir = std::env::temp_dir().join(format!("pb-zip-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let zip_path = dir.join("t.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let opts = zip::write::SimpleFileOptions::default();
            w.start_file("ffmpeg-7.1/bin/ffmpeg.exe", opts).unwrap();
            w.write_all(b"FF").unwrap();
            w.start_file("ffmpeg-7.1/bin/ffprobe.exe", opts).unwrap();
            w.write_all(b"FP").unwrap();
            w.start_file("../../evil.exe", opts).unwrap();
            w.write_all(b"NO").unwrap();
            w.finish().unwrap();
        }
        let out = dir.join("bin");
        std::fs::create_dir_all(&out).unwrap();
        extract_exes(&zip_path, &out, &["ffmpeg.exe", "ffprobe.exe"]).unwrap();
        assert_eq!(std::fs::read(out.join("ffmpeg.exe")).unwrap(), b"FF");
        assert_eq!(std::fs::read(out.join("ffprobe.exe")).unwrap(), b"FP");
        assert!(!dir.join("evil.exe").exists() && !out.join("evil.exe").exists());
        assert!(extract_exes(&zip_path, &out, &["deno.exe"]).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
