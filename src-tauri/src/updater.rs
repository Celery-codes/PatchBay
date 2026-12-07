//! In-app updates from the project's GitHub releases. Update packages are
//! signature-checked against the public key in tauri.conf.json before they
//! are installed.

use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

use crate::app::state;
use crate::types::UpdateInfo;

#[derive(Serialize, Clone)]
struct UpdateProgress {
    /// "checking" | "none" | "downloading" | "installing" | "error"
    phase: String,
    percent: Option<f64>,
    error: Option<String>,
}

fn progress(app: &AppHandle, phase: &str, percent: Option<f64>, error: Option<String>) {
    let _ = app.emit("update:progress", UpdateProgress { phase: phase.to_string(), percent, error });
}

/// Look for a newer release. `announce` also reports "checking", "none" and
/// errors to the UI (a manual check); the quiet startup check only speaks up
/// when there is something to install.
pub async fn check(app: &AppHandle, announce: bool) -> Result<Option<UpdateInfo>, String> {
    if announce {
        progress(app, "checking", None, None);
    }
    let result = async {
        let updater = app.updater().map_err(|e| e.to_string())?;
        updater.check().await.map_err(|e| e.to_string())
    }
    .await;
    let st = state(app);
    match result {
        Ok(Some(update)) => {
            let info = UpdateInfo {
                version: update.version.clone(),
                current_version: update.current_version.clone(),
                notes: update.body.clone().filter(|b| !b.trim().is_empty()),
            };
            *st.pending_update.lock().await = Some(update);
            *st.update_info.lock() = Some(info.clone());
            let _ = app.emit("update:available", &info);
            Ok(Some(info))
        }
        Ok(None) => {
            *st.pending_update.lock().await = None;
            *st.update_info.lock() = None;
            if announce {
                progress(app, "none", None, None);
            }
            Ok(None)
        }
        Err(e) => {
            eprintln!("[update] check failed: {e}");
            if announce {
                progress(app, "error", None, Some(e.clone()));
            }
            Err(e)
        }
    }
}

/// Download and install the update found by `check`, then restart into it.
pub async fn install(app: &AppHandle) -> Result<(), String> {
    let st = state(app);
    // Cloned, not taken: a failed download can simply be retried.
    let Some(update) = st.pending_update.lock().await.clone() else {
        return Err("No update is ready to install.".to_string());
    };
    progress(app, "downloading", Some(0.0), None);
    let mut received: u64 = 0;
    let mut last_percent = -1i64;
    let on_chunk = {
        let app = app.clone();
        move |chunk: usize, total: Option<u64>| {
            received += chunk as u64;
            if let Some(total) = total.filter(|t| *t > 0) {
                let pct = (received * 100 / total) as i64;
                if pct != last_percent {
                    last_percent = pct;
                    progress(&app, "downloading", Some(received as f64 / total as f64), None);
                }
            }
        }
    };
    let on_done = {
        let app = app.clone();
        move || progress(&app, "installing", None, None)
    };
    match update.download_and_install(on_chunk, on_done).await {
        Ok(()) => {
            st.quitting.store(true, std::sync::atomic::Ordering::SeqCst);
            app.restart();
        }
        Err(e) => {
            let msg = e.to_string();
            progress(app, "error", None, Some(msg.clone()));
            Err(msg)
        }
    }
}
