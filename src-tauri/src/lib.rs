//! Revate: a local-first screen recorder and editor.
//!
//! `capture`, `audio` and `input` record; `trail`, `plan`, `motion`, `layout`
//! and `timeline` work out what the video should do; `render` draws it; `export`
//! writes it; `commands` is the only part the interface talks to.

pub mod ai;
pub mod audio;
pub mod capture;
pub mod cli;
pub mod commands;
pub mod dub;
pub mod edit;
pub mod events;
pub mod export;
pub mod guide;
pub mod import;
pub mod input;
pub mod layout;
pub mod mcp;
pub mod media;
pub mod motion;
pub mod plan;
pub mod render;
pub mod scroll;
pub mod settings;
pub mod state;
pub mod target;
pub mod timeline;
pub mod trail;
pub mod tray;
pub mod utils;

use tauri::Manager;

use state::RecordingState;

pub fn run() {
    if let Some(code) = cli::run(std::env::args().skip(1).collect()) {
        std::process::exit(code);
    }
    tauri::Builder::default()
        // First, so that a second launch ends before it does anything else.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| match tray::asked(&args) {
            Some(action) => tray::act(app, action),
            None => tray::open(app),
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(RecordingState::default())
        .manage(settings::SettingsState::default())
        .manage(commands::editor::EditorState::default())
        .manage(commands::export::ExportState::default())
        .setup(|app| {
            settings::load(app.handle());
            tray::create(app.handle());
            if let Some(action) = tray::asked(&std::env::args().collect::<Vec<_>>()) {
                tray::act(app.handle(), action);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            commands::recording::drawing_event(window, event);
            // Tauri forgets a window before reporting it destroyed, so an empty
            // list means the last one has closed.
            if matches!(event, tauri::WindowEvent::Destroyed)
                && window.app_handle().webview_windows().is_empty()
                && !tray::keeps_running(window.app_handle())
            {
                window.app_handle().exit(0);
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::displays::list_display_rects,
            commands::displays::get_selected_display,
            commands::displays::open_display_picker,
            commands::displays::close_all_pickers,
            commands::displays::display_chosen,
            commands::recording::system_check,
            commands::recording::list_audio_inputs,
            commands::recording::list_system_audio_devices,
            commands::recording::list_cameras,
            commands::recording::list_windows,
            commands::recording::start_recording,
            commands::recording::share_screen,
            commands::recording::stop_sharing,
            commands::recording::recording_status,
            commands::recording::toggle_pause,
            commands::recording::mark_moment,
            commands::recording::can_draw,
            commands::recording::toggle_drawing,
            commands::recording::stop_recording,
            commands::recording::cancel_recording,
            commands::recording::take_picture,
            commands::recording::toggle_prompter,
            commands::recording::remember_choice,
            commands::recording::take_notice,
            settings::get_settings,
            settings::save_settings,
            settings::pause_shortcuts,
            commands::editor::open_project,
            commands::editor::set_edit,
            commands::editor::look_at_clicks,
            commands::editor::preview_frame,
            commands::editor::preview_sound,
            commands::editor::waveform,
            commands::editor::suggest_pace,
            commands::editor::make_captions,
            commands::editor::find_secrets,
            commands::editor::speak,
            commands::editor::translate_project,
            commands::editor::read_text,
            commands::editor::cancel_task,
            commands::editor::add_file,
            commands::editor::list_presets,
            commands::editor::save_preset,
            commands::editor::open_editor,
            commands::editor::new_recording,
            commands::export::export_video,
            commands::export::cancel_export,
            commands::export::save_picture,
            commands::export::save_captions,
            commands::export::save_guide,
            commands::export::save_scroll,
            commands::export::save_demo,
            commands::export::show_in_folder,
            commands::projects::open_projects_window,
            commands::projects::list_projects,
            commands::projects::rename_project,
            commands::projects::delete_project,
            commands::projects::import_project,
        ])
        .build(tauri::generate_context!())
        .expect("error while running Revate")
        .run(|app, event| match event {
            // The last window closing, as opposed to `exit`, which has a code.
            tauri::RunEvent::ExitRequested { code: None, api, .. } if tray::keeps_running(app) => api.prevent_exit(),
            #[cfg(target_os = "macos")]
            tauri::RunEvent::Reopen { has_visible_windows: false, .. } => tray::open(app),
            _ => {}
        });
}
