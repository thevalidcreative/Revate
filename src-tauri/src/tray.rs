//! Working without a window: the tray icon, and what shortcuts and
//! `revate record` do.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{TrayIcon, TrayIconBuilder};
use tauri::{AppHandle, Manager, Wry};

use crate::commands::{editor, projects, recording};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    /// Start, or stop when recording.
    Record,
    Picture,
    Pause,
    Mark,
    Draw,
}

/// The action in the arguments of `revate record` and the like.
pub fn asked(args: &[String]) -> Option<Action> {
    match args.get(1)?.as_str() {
        "record" => Some(Action::Record),
        "screenshot" => Some(Action::Picture),
        "pause" => Some(Action::Pause),
        "mark" => Some(Action::Mark),
        "draw" => Some(Action::Draw),
        _ => None,
    }
}

/// Do it, and say so in a window if it went wrong.
pub fn act(app: &AppHandle, action: Action) {
    static STARTING: AtomicBool = AtomicBool::new(false);
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let result = match action {
            Action::Record if recording::is_recording(&app) => {
                // A failure is reported by the command itself.
                let _ = recording::stop_recording(app.clone(), app.state()).await;
                Ok(())
            }
            Action::Record | Action::Picture => {
                // A second press while the first is at work means nothing.
                if STARTING.swap(true, Ordering::SeqCst) {
                    return;
                }
                let result = recording::start_quickly(&app, action == Action::Picture).await;
                STARTING.store(false, Ordering::SeqCst);
                result
            }
            _ if !recording::is_recording(&app) => Ok(()),
            Action::Pause => recording::toggle_pause(app.clone()).await,
            Action::Mark => {
                recording::mark_moment(app.clone(), app.state());
                Ok(())
            }
            Action::Draw => {
                if let Err(error) = recording::toggle_drawing(app.clone(), app.state()).await {
                    eprintln!("[drawing] {error}");
                }
                Ok(())
            }
        };
        if let Err(error) = result {
            recording::complain(&app, error);
        }
    });
}

/// Bring Revate to the front, for a second launch or a click on its icon.
pub fn open(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if recording::is_busy(&app) {
            return;
        }
        let open = ["editor", "main", "projects"].iter().find_map(|label| app.get_webview_window(label));
        match open {
            Some(window) => {
                let _ = window.show();
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            None => {
                let _ = editor::open_recorder(&app);
            }
        }
    });
}

struct Tray {
    icon: TrayIcon,
    record: MenuItem<Wry>,
    /// Only of use while recording.
    during: Vec<MenuItem<Wry>>,
    pause: MenuItem<Wry>,
    /// Only of use otherwise.
    picture: MenuItem<Wry>,
}

pub fn create(app: &AppHandle) {
    match build(app) {
        Ok(tray) => {
            app.manage(tray);
        }
        Err(error) => eprintln!("[tray] the icon could not be shown: {error}"),
    }
}

fn build(app: &AppHandle) -> tauri::Result<Tray> {
    let item = |id: &str, text: &str, enabled| MenuItem::with_id(app, id, text, enabled, None::<&str>);
    let line = || PredefinedMenuItem::separator(app);
    let record = item("record", "Start recording", true)?;
    let picture = item("picture", "Take a screenshot", true)?;
    let pause = item("pause", "Pause", false)?;
    let mark = item("mark", "Mark this moment", false)?;
    let draw = item("draw", "Draw on the screen", false)?;
    let (open_item, list) = (item("open", "Open Revate", true)?, item("projects", "Projects", true)?);
    let quit_item = item("quit", "Quit Revate", true)?;
    let menu = Menu::with_items(
        app,
        &[&record, &picture, &line()?, &pause, &mark, &draw, &line()?, &open_item, &list, &line()?, &quit_item],
    )?;
    let builder = TrayIconBuilder::with_id("revate")
        .tooltip("Revate")
        .icon_templated(icon(app, false))
        .menu(&menu)
        // Elsewhere a plain click opens the app, as people expect there.
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id().as_ref() {
            "record" => act(app, Action::Record),
            "picture" => act(app, Action::Picture),
            "pause" => act(app, Action::Pause),
            "mark" => act(app, Action::Mark),
            "draw" => act(app, Action::Draw),
            "open" => open(app),
            "projects" => {
                let app = app.clone();
                tauri::async_runtime::spawn(async move { projects::open_projects_window(app).await });
            }
            "quit" => recording::quit(app),
            _ => {}
        });
    #[cfg(not(target_os = "macos"))]
    let builder = builder.on_tray_icon_event(|icon, event| {
        use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
        if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
            open(icon.app_handle());
        }
    });
    let icon = builder.build(app)?;
    Ok(Tray { icon, record, during: vec![pause.clone(), mark, draw], pause, picture })
}

/// Follow the recording: `idle`, `recording`, `paused` or `finishing`.
pub fn refresh(app: &AppHandle, phase: &str) {
    let Some(tray) = app.try_state::<Tray>() else { return };
    let recording = matches!(phase, "recording" | "paused");
    let _ = tray.record.set_text(if recording { "Stop recording" } else { "Start recording" });
    let _ = tray.record.set_enabled(phase != "finishing");
    let _ = tray.pause.set_text(if phase == "paused" { "Resume" } else { "Pause" });
    let _ = tray.picture.set_enabled(phase == "idle");
    for item in &tray.during {
        let _ = item.set_enabled(recording);
    }
    let icon = Some(icon(app, recording));
    // Red has to stay red, so that one is not for the system to colour.
    let _ = if recording { tray.icon.set_icon(icon) } else { tray.icon.set_icon_templated(icon) };
    let _ = tray.icon.set_tooltip(Some(if recording { "Revate is recording" } else { "Revate" }));
}

/// The app's icon, which macOS wants as a plain shape, or a red dot.
fn icon(app: &AppHandle, recording: bool) -> Image<'static> {
    if !recording && !cfg!(target_os = "macos") {
        if let Some(icon) = app.default_window_icon() {
            return icon.clone().to_owned();
        }
    }
    dot(recording)
}

/// A ring around a dot; red, with a square in it, while recording.
fn dot(recording: bool) -> Image<'static> {
    const SIZE: u32 = 44;
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    // How much of a pixel lies inside an edge `d` away.
    let inside = |d: f32| (d + 0.5).clamp(0.0, 1.0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (dx, dy) = (x as f32 - 21.5, y as f32 - 21.5);
            let r = dx.hypot(dy);
            if recording {
                let white = (inside(7.0 - dx.abs().max(dy.abs())) * 255.0) as u8;
                pixels.extend([239, white.max(68), white.max(68), (inside(19.0 - r) * 255.0) as u8]);
            } else {
                let shape = (inside(19.0 - r) * inside(r - 15.0)).max(inside(9.0 - r));
                pixels.extend([0, 0, 0, (shape * 255.0) as u8]);
            }
        }
    }
    Image::new_owned(pixels, SIZE, SIZE)
}

/// Whether the icon can be seen. Some Linux desktops have no place for one.
pub fn is_visible(app: &AppHandle) -> bool {
    app.try_state::<Tray>().is_some() && has_place()
}

#[cfg(target_os = "linux")]
fn has_place() -> bool {
    use futures_lite::future::block_on;
    let watched = || {
        let bus = block_on(zbus::Connection::session()).ok()?;
        let watcher = "org.kde.StatusNotifierWatcher";
        let proxy = block_on(zbus::Proxy::new(&bus, watcher, "/StatusNotifierWatcher", watcher)).ok()?;
        block_on(proxy.get_property::<bool>("IsStatusNotifierHostRegistered")).ok()
    };
    watched().unwrap_or(false)
}

#[cfg(not(target_os = "linux"))]
fn has_place() -> bool {
    true
}

/// Closing the last window leaves Revate running, but only where it can be found again.
pub fn keeps_running(app: &AppHandle) -> bool {
    crate::settings::current(app).keep_running && is_visible(app)
}

/// Give a window that has just been opened time to say what to record.
pub const PATIENCE: Duration = Duration::from_secs(5);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_desktop_shortcut_can_ask_for_an_action() {
        let args = |list: &[&str]| asked(&list.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert_eq!(args(&["revate", "record"]), Some(Action::Record));
        assert_eq!(args(&["revate", "screenshot"]), Some(Action::Picture));
        assert_eq!(args(&["revate"]), None);
        assert_eq!(args(&["revate", "--flag"]), None);
    }

    #[test]
    fn the_drawn_icons_are_round() {
        for recording in [false, true] {
            let icon = dot(recording);
            let alpha = |x: usize, y: usize| icon.rgba()[(y * 44 + x) * 4 + 3];
            assert_eq!((alpha(0, 0), alpha(21, 21), alpha(4, 21)), (0, 255, 255));
        }
    }
}
