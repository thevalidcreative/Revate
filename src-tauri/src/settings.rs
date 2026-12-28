//! What the user set for the whole app: shortcuts, and staying in the tray.

use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::capture::platform::is_wayland;
use crate::tray::{self, Action};

const FILE: &str = "settings.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// Closing the last window leaves Revate in the tray.
    pub keep_running: bool,
    pub shortcuts: Shortcuts,
}

impl Default for Settings {
    fn default() -> Self {
        Self { keep_running: true, shortcuts: Shortcuts::default() }
    }
}

/// Such as `Control+Shift+Digit2`; empty for none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Shortcuts {
    pub record: String,
    pub picture: String,
    pub pause: String,
    pub mark: String,
    pub draw: String,
}

/// Control on macOS too, where Command + Shift + 3, 4 and 5 take screenshots.
impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            record: "Control+Shift+Digit2".into(),
            // The others take keys from other apps only during a recording.
            picture: String::new(),
            pause: "Control+Shift+Digit3".into(),
            mark: "Control+Shift+Digit4".into(),
            draw: "Control+Shift+Digit5".into(),
        }
    }
}

impl Shortcuts {
    /// The ones that are set.
    fn used(&self) -> Vec<(Action, &str)> {
        let all = [
            (Action::Record, &self.record),
            (Action::Picture, &self.picture),
            (Action::Pause, &self.pause),
            (Action::Mark, &self.mark),
            (Action::Draw, &self.draw),
        ];
        all.into_iter().filter(|(_, keys)| !keys.is_empty()).map(|(action, keys)| (action, keys.as_str())).collect()
    }

    fn has_repeats(&self) -> bool {
        let used = self.used();
        used.iter().enumerate().any(|(i, (_, keys))| used[..i].iter().any(|(_, other)| other == keys))
    }
}

#[derive(Default)]
pub struct SettingsState {
    now: Mutex<Settings>,
    /// Shortcuts another app holds.
    taken: Mutex<Vec<Action>>,
}

/// Everything the settings page shows.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPage {
    settings: Settings,
    taken: Vec<Action>,
    /// This desktop lets apps react to keys pressed elsewhere.
    shortcuts_work: bool,
    /// This desktop shows tray icons.
    tray: bool,
}

fn file() -> Option<PathBuf> {
    Some(crate::cli::folder().ok()?.join(FILE))
}

pub fn load(app: &AppHandle) {
    let saved = file().and_then(|file| std::fs::read(file).ok());
    let settings = saved.and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
    *app.state::<SettingsState>().now.lock().unwrap() = settings;
    relisten(app);
}

pub fn current(app: &AppHandle) -> Settings {
    app.state::<SettingsState>().now.lock().unwrap().clone()
}

/// Whether pressing the keys for this will do something.
pub fn works(app: &AppHandle, action: Action) -> bool {
    !is_wayland()
        && current(app).shortcuts.used().iter().any(|(a, _)| *a == action)
        && !app.state::<SettingsState>().taken.lock().unwrap().contains(&action)
}

/// The working shortcuts, in the words [`crate::trail`] uses.
pub fn own_keys(app: &AppHandle) -> Vec<Vec<String>> {
    if is_wayland() {
        return Vec::new();
    }
    current(app).shortcuts.used().iter().map(|(_, keys)| crate::trail::shown_keys(keys)).collect()
}

/// Take the keys. Those that only matter during a recording are otherwise left
/// to other apps.
///
/// Each change holds up the windows for a moment, so nothing is done twice.
pub fn listen(app: &AppHandle, recording: bool) {
    apply(app, recording, false);
}

/// Take changed keys, and find out for all of them whether they are free.
fn relisten(app: &AppHandle) {
    if !is_wayland() {
        let _ = app.global_shortcut().unregister_all();
    }
    apply(app, crate::commands::recording::is_recording(app), true);
}

fn apply(app: &AppHandle, recording: bool, check_all: bool) {
    // Registering would seem to work, but only old X11 apps would trigger them.
    if is_wayland() {
        return;
    }
    let keyboard = app.global_shortcut();
    let state = app.state::<SettingsState>();
    let mut taken = if check_all { Vec::new() } else { state.taken.lock().unwrap().clone() };
    for (action, keys) in current(app).shortcuts.used() {
        let wanted = recording || matches!(action, Action::Record | Action::Picture);
        let mut held = keyboard.is_registered(keys);
        if !held && (wanted || check_all) {
            let result = keyboard.on_shortcut(keys, move |app, _, press| {
                if press.state == ShortcutState::Pressed {
                    tray::act(app, action);
                }
            });
            taken.retain(|other| *other != action);
            match result {
                Ok(()) => held = true,
                Err(error) => {
                    eprintln!("[shortcuts] {keys} is not available: {error}");
                    taken.push(action);
                }
            }
        }
        if held && !wanted {
            let _ = keyboard.unregister(keys);
        }
    }
    push_release(app);
    *state.taken.lock().unwrap() = taken;
}

/// On X11 the shortcut library leaves its request to give keys back lying until
/// it has to ask for something, so other apps would go without them. Dropping a
/// shortcut that was never taken makes it ask.
fn push_release(app: &AppHandle) {
    if cfg!(target_os = "linux") {
        let _ = app.global_shortcut().unregister("Control+Alt+Shift+Super+F24");
    }
}

#[tauri::command]
pub async fn get_settings(app: AppHandle, state: State<'_, SettingsState>) -> Result<SettingsPage, String> {
    let taken = state.taken.lock().unwrap().clone();
    let tray = crate::commands::recording::blocking({
        let app = app.clone();
        move || Ok(tray::is_visible(&app))
    })
    .await?;
    Ok(SettingsPage { settings: current(&app), taken, shortcuts_work: !is_wayland(), tray })
}

#[tauri::command]
pub async fn save_settings(
    app: AppHandle,
    state: State<'_, SettingsState>,
    settings: Settings,
) -> Result<SettingsPage, String> {
    if settings.shortcuts.has_repeats() {
        return Err("Those keys already do something else in Revate".into());
    }
    let file = file().ok_or("no data folder on this system")?;
    let text = serde_json::to_vec_pretty(&settings).map_err(|e| e.to_string())?;
    let write = || {
        std::fs::create_dir_all(file.parent().unwrap_or(&file))?;
        std::fs::write(&file, text)
    };
    write().map_err(|e| format!("the settings could not be saved: {e}"))?;
    *state.now.lock().unwrap() = settings;
    relisten(&app);
    get_settings(app, state).await
}

/// Let go of all keys while the settings page waits for new ones, or take them back.
#[tauri::command]
pub async fn pause_shortcuts(app: AppHandle, paused: bool) -> Result<(), String> {
    if !paused {
        listen(&app, crate::commands::recording::is_recording(&app));
    } else if !is_wayland() {
        app.global_shortcut().unregister_all().map_err(|e| e.to_string())?;
        push_release(&app);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_or_partial_settings_keep_the_defaults() {
        let read = |text| serde_json::from_str::<Settings>(text).unwrap();
        assert_eq!(read("{}"), Settings::default());
        let some = read(r#"{"keepRunning":false,"shortcuts":{"pause":""}}"#);
        assert!(!some.keep_running && some.shortcuts.pause.is_empty());
        assert_eq!(some.shortcuts.record, "Control+Shift+Digit2");
    }

    #[test]
    fn one_shortcut_cannot_do_two_things() {
        let mut keys = Shortcuts::default();
        assert!(!keys.has_repeats());
        keys.pause.clear();
        assert!(!keys.has_repeats(), "two without keys are not a clash");
        keys.picture = keys.record.clone();
        assert!(keys.has_repeats());
    }
}
