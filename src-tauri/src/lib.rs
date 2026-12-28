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
pub mod state;
pub mod target;
pub mod timeline;
pub mod trail;
pub mod utils;

use tauri::{Emitter, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use state::RecordingState;

/// Work anywhere while recording: `(keys, event)`. Control on macOS too, where
/// Command + Shift + 3, 4 and 5 take screenshots.
const SHORTCUTS: [(&str, &str); 4] = [
    ("Control+Shift+Digit2", "shortcut-stop"),
    ("Control+Shift+Digit3", "shortcut-pause"),
    ("Control+Shift+Digit4", "shortcut-mark"),
    ("Control+Shift+Digit5", "shortcut-draw"),
];

/// Turn the shortcuts on for the length of a recording only, so they never take
/// keys away from other apps the rest of the time. True when all of them work.
pub fn set_shortcuts(app: &tauri::AppHandle, on: bool) -> bool {
    // Registering would seem to work, but only old X11 apps would trigger them.
    if capture::platform::is_wayland() {
        return false;
    }
    let shortcuts = app.global_shortcut();
    let mut all = true;
    for (keys, event) in SHORTCUTS {
        let result = if on {
            shortcuts.on_shortcut(keys, move |app, _, press| {
                if press.state == ShortcutState::Pressed {
                    let _ = app.emit(event, ());
                }
            })
        } else {
            shortcuts.unregister(keys)
        };
        if let (true, Err(error)) = (on, result) {
            eprintln!("[shortcuts] {keys} is not available: {error}");
            all = false;
        }
    }
    all
}

pub fn run() {
    if let Some(code) = cli::run(std::env::args().skip(1).collect()) {
        std::process::exit(code);
    }
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(RecordingState::default())
        .manage(commands::editor::EditorState::default())
        .manage(commands::export::ExportState::default())
        .on_window_event(|window, event| {
            commands::recording::drawing_event(window, event);
            // Tauri forgets a window before reporting it destroyed, so an empty
            // list means the last one has closed.
            if matches!(event, tauri::WindowEvent::Destroyed)
                && window.app_handle().webview_windows().is_empty()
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
        .run(tauri::generate_context!())
        .expect("error while running Revate");
}
