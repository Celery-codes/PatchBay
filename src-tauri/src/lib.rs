mod app;
mod audio;
mod clipboard;
mod commands;
mod library;
mod packs;
mod tools;
mod tuna;
mod types;
mod updater;
mod voicemod;
mod voices;
mod vbcable;

pub fn run() {
    tauri::Builder::default()
        // Must be first: a second launch just surfaces the running instance
        // (and hands over a sound pack it was asked to open).
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            app::show_window(app);
            app::open_packs(app, &args);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| app::on_shortcut(app, shortcut, event.state()))
                .build(),
        )
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| app::setup(app.handle()))
        .on_window_event(app::on_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::settings_get,
            commands::settings_update,
            commands::library_get,
            commands::library_import_files,
            commands::library_import_url,
            commands::library_add_capture,
            commands::library_update_sound,
            commands::library_remove_sound,
            commands::library_add_folder,
            commands::library_remove_folder,
            commands::library_scan_voicemod,
            commands::library_import_voicemod,
            commands::library_share,
            commands::dialog_pick_audio,
            commands::community_search,
            commands::community_preview,
            commands::community_add,
            commands::devices_list,
            commands::router_status,
            commands::router_refresh,
            commands::loopback_status,
            commands::loopback_list_processes,
            commands::vbcable_install,
            commands::tools_status,
            commands::tools_install_deps,
            commands::pad_trigger,
            commands::clip_stop,
            commands::clips_stop_all,
            commands::clips_active,
            commands::sound_waveform,
            commands::preview_segment,
            commands::monitor_override,
            commands::spectrum_enable,
            commands::voices_list,
            commands::voice_save,
            commands::voice_delete,
            commands::voice_set_hotkey,
            commands::voice_preview,
            commands::voice_export_code,
            commands::voice_export_file,
            commands::voice_import_code,
            commands::voice_import_file,
            commands::capture_state,
            commands::capture_arm,
            commands::capture_clip_that,
            commands::capture_toggle_record,
            commands::capture_take_pending,
            commands::app_version,
            commands::update_info,
            commands::update_check,
            commands::update_install,
            commands::app_quit,
        ])
        .build(tauri::generate_context!())
        .expect("error while starting PatchBay")
        .run(app::on_run_event);
}
