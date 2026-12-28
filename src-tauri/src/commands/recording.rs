//! Starting, pausing and finishing recordings.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::audio::capture as audio;
use crate::capture::camera::{self, CameraDevice};
use crate::capture::platform::{self, normalize_area, ScreenSource};
use crate::capture::session::{finish, Sources, Take};
use crate::capture::windows::{self, WindowInfo};
use crate::commands::displays::list_display_rects;
use crate::input::tracker::Tracker;
use crate::state::{ActiveTake, Phase, RecordingState};
use crate::utils::capture_meta::{write_capture_meta, CaptureMeta, PixelRect};
use crate::utils::clock::Clock;
use crate::utils::{ffmpeg, paths};

/// Sent to every window whenever the recording phase changes.
pub const RECORDING_EVENT: &str = "recording-changed";
/// Sent when there is something to tell the user; see [`take_notice`].
const NOTICE_EVENT: &str = "notice";
const MARKED_EVENT: &str = "marked";
/// Problems to tell the user about once the editor is open.
pub const NOTICES_FILE: &str = "notices.json";
/// How long the system needs to take a hidden window off the screen.
const HIDE_DELAY: Duration = Duration::from_millis(250);
const CONTROLS_LABEL: &str = "controls";
/// Size of the control bar, in logical pixels.
const BAR: (f64, f64) = (336.0, 56.0);
const MAIN_LABEL: &str = "main";
const DRAWING_LABEL: &str = "drawing";
const PROMPTER_LABEL: &str = "prompter";

#[derive(Debug, Clone, Serialize)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
}

#[tauri::command]
pub async fn list_audio_inputs() -> Result<Vec<AudioDevice>, String> {
    let names = blocking(audio::microphones).await?;
    Ok(names.into_iter().map(|name| AudioDevice { id: name.clone(), name }).collect())
}

#[tauri::command]
pub async fn list_system_audio_devices() -> Result<Vec<AudioDevice>, String> {
    let sources = blocking(|| Ok(audio::system_sources())).await?;
    Ok(sources.into_iter().map(|(id, name)| AudioDevice { id, name }).collect())
}

#[tauri::command]
pub async fn list_cameras() -> Result<Vec<CameraDevice>, String> {
    blocking(|| Ok(camera::list())).await
}

#[tauri::command]
pub async fn list_windows() -> Result<Vec<WindowInfo>, String> {
    blocking(|| Ok(windows::list())).await
}

/// Anything that would stop a recording from working, checked up front.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemCheck {
    pub platform: &'static str,
    pub ffmpeg: bool,
    pub wayland: bool,
    /// False when clicks cannot be seen on this Wayland desktop.
    pub clicks: bool,
}

#[tauri::command]
pub async fn system_check() -> Result<SystemCheck, String> {
    blocking(|| {
        Ok(SystemCheck {
            platform: std::env::consts::OS,
            ffmpeg: ffmpeg::available(),
            wayland: platform::is_wayland(),
            clicks: clicks_visible(),
        })
    })
    .await
}

/// Everywhere else clicks come with the pointer.
fn clicks_visible() -> bool {
    #[cfg(target_os = "linux")]
    if platform::is_wayland() {
        return crate::input::evdev::can_see_clicks();
    }
    true
}

/// Have the desktop ask what to share, on Wayland. The answer is kept for the
/// next recording or screenshot.
#[tauri::command]
pub async fn share_screen(state: State<'_, RecordingState>, window: bool) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if platform::is_wayland() {
        use crate::capture::portal::Kind;
        let kind = if window { Kind::Window } else { Kind::Screen };
        let cast = blocking(move || platform::Cast::ask(kind)).await?;
        *state.cast.lock().unwrap() = Some(Arc::new(cast));
    }
    let _ = (state, window);
    Ok(())
}

/// Give the shared screen back without recording it.
#[tauri::command]
pub async fn stop_sharing(state: State<'_, RecordingState>) -> Result<(), String> {
    let cast = state.cast.lock().unwrap().take();
    blocking(move || Ok(drop(cast))).await
}

/// What the recorder window asks for.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RecordOptions {
    pub display_index: usize,
    /// Part of the display, relative to its corner, in physical pixels.
    pub area: Option<PixelRect>,
    /// Record where this window is now.
    pub window_id: Option<u32>,
    /// Ask for a window rather than a screen, on Wayland.
    pub window: bool,
    pub mic: Option<String>,
    pub system_audio: Option<String>,
    pub camera: Option<String>,
    pub fps: u32,
    /// Hide the pointer entirely instead of drawing an improved one.
    pub hide_cursor: bool,
}

impl Default for RecordOptions {
    fn default() -> Self {
        Self {
            display_index: 0,
            area: None,
            window_id: None,
            window: false,
            mic: None,
            system_audio: None,
            camera: None,
            fps: 60,
            hide_cursor: false,
        }
    }
}

#[tauri::command]
pub async fn start_recording(
    app: AppHandle,
    state: State<'_, RecordingState>,
    options: RecordOptions,
) -> Result<(), String> {
    {
        let mut phase = state.phase.lock().unwrap();
        if !matches!(*phase, Phase::Idle) {
            return Err("a recording is already in progress".into());
        }
        *phase = Phase::Starting;
    }
    // Out of the way first, or the opening frames would show Revate itself.
    hide_windows(&app);
    let _ = blocking(|| Ok(std::thread::sleep(HIDE_DELAY))).await;
    let result = begin(&app, options).await;
    let mut phase = state.phase.lock().unwrap();
    match result {
        Ok(active) => {
            let (recorded, whole_screen) = (active.area, active.whole_screen);
            *phase = Phase::Recording(Box::new(active));
            drop(phase);
            crate::settings::listen(&app, true);
            let shortcuts = crate::settings::works(&app, crate::tray::Action::Record);
            show_controls(&app, recorded, shortcuts, whole_screen);
            announce(&app, "recording");
            Ok(())
        }
        Err(error) => {
            *phase = Phase::Idle;
            drop(phase);
            bring_back(&app);
            Err(error)
        }
    }
}

/// Pointer events are in points on macOS, measured from the primary display.
fn primary_scale(displays: &[crate::commands::displays::DisplayRect]) -> f64 {
    displays.iter().find(|d| d.is_primary).map_or(1.0, |d| d.scale_factor)
}

/// The display the options mean, with its bounds, its recordable part and the
/// area to record.
struct Target {
    displays: Vec<crate::commands::displays::DisplayRect>,
    bounds: PixelRect,
    full: PixelRect,
    area: PixelRect,
    cast: Option<Arc<platform::Cast>>,
}

async fn target(app: &AppHandle, options: &RecordOptions) -> Result<Target, String> {
    #[cfg(target_os = "linux")]
    if platform::is_wayland() {
        let cast = app.state::<RecordingState>().cast.lock().unwrap().take();
        let cast = cast.ok_or("Choose what to record first")?;
        let all = PixelRect::new(0, 0, cast.width, cast.height);
        return Ok(Target { displays: Vec::new(), bounds: all, full: all, area: all, cast: Some(cast) });
    }
    let displays = list_display_rects(app.clone()).await?;
    let mut display = displays
        .get(options.display_index)
        .cloned()
        .ok_or("that display is not connected any more")?;

    let mut wanted = options.area.map(|a| PixelRect::new(display.x + a.x, display.y + a.y, a.width, a.height));
    if let Some(id) = options.window_id {
        let window = blocking(move || Ok(windows::list().into_iter().find(|w| w.id == id)))
            .await?
            .ok_or("that window was closed")?;
        // macOS reports windows in points, everything else in pixels.
        let on = |d: &crate::commands::displays::DisplayRect| {
            let scale = if cfg!(target_os = "macos") { d.scale_factor } else { 1.0 };
            let px = |v: f64| (v * scale).round();
            let rect = PixelRect::new(
                px(window.rect.x as f64) as i32,
                px(window.rect.y as f64) as i32,
                px(window.rect.width as f64) as u32,
                px(window.rect.height as f64) as u32,
            );
            let cx = rect.x + rect.width as i32 / 2;
            let cy = rect.y + rect.height as i32 / 2;
            let inside = cx >= d.x && cy >= d.y && cx < d.x + d.width as i32 && cy < d.y + d.height as i32;
            inside.then_some(rect)
        };
        let (host, rect) = displays
            .iter()
            .find_map(|d| on(d).map(|r| (d.clone(), r)))
            .ok_or("that window is not on a visible screen")?;
        display = host;
        wanted = Some(rect);
    }

    let full = PixelRect::new(display.x, display.y, display.width & !1, display.height & !1);
    let bounds = PixelRect::new(display.x, display.y, display.width, display.height);
    let area = match wanted {
        Some(rect) => normalize_area(rect, bounds).ok_or("the selected area is too small")?,
        None => full,
    };
    Ok(Target { displays, bounds, full, area, cast: None })
}

#[cfg(target_os = "linux")]
fn shared_pointer(cast: &platform::Cast) -> Option<(f64, f64)> {
    cast.pointer_position()
}

#[cfg(target_os = "linux")]
fn has_pointer(cast: &platform::Cast) -> bool {
    cast.pointer == crate::capture::portal::Pointer::Separate
}

#[cfg(target_os = "linux")]
fn shows_screen(cast: &platform::Cast) -> bool {
    cast.kind == crate::capture::portal::Kind::Screen
}

#[cfg(not(target_os = "linux"))]
fn shows_screen(cast: &platform::Cast) -> bool {
    match *cast {}
}

#[cfg(not(target_os = "linux"))]
fn shared_pointer(cast: &platform::Cast) -> Option<(f64, f64)> {
    match *cast {}
}

#[cfg(not(target_os = "linux"))]
fn has_pointer(cast: &platform::Cast) -> bool {
    match *cast {}
}

async fn begin(app: &AppHandle, options: RecordOptions) -> Result<ActiveTake, String> {
    let Target { displays, bounds, full, area, cast } = target(app, &options).await?;
    let fps = options.fps.clamp(10, 120);
    let dir = paths::new_project_dir(app).map_err(|e| e.to_string())?;
    let display_count = displays.len();
    let event_scale = if cfg!(target_os = "macos") { primary_scale(&displays) } else { 1.0 };
    let pointer = match &cast {
        Some(cast) => shared_pointer(cast),
        None => app.cursor_position().ok().map(|p| (p.x / event_scale, p.y / event_scale)),
    };

    let own_keys = crate::settings::own_keys(app);
    let whole_screen = cast.as_deref().is_some_and(shows_screen);
    let opened = blocking({
        let dir = dir.clone();
        move || {
            let clock = Arc::new(Clock::start());
            let mut warnings = Vec::new();
            // The trail comes first: whether it works decides who draws the pointer.
            let started = match &cast {
                Some(cast) if !has_pointer(cast) => Err(anyhow::anyhow!(
                    "mouse effects are off for this recording because this desktop draws the pointer itself"
                )),
                _ => Tracker::start(&dir, clock.clone(), pointer),
            };
            let tracker = match started {
                Ok(tracker) => Some(tracker),
                Err(error) => {
                    warnings.push(error.to_string());
                    None
                }
            };
            let draw_cursor = tracker.is_none() && !options.hide_cursor;
            write_capture_meta(
                &dir,
                &CaptureMeta {
                    display: bounds,
                    primary_scale_factor: event_scale,
                    region: (area != bounds).then_some(area),
                    fps,
                    cursor_baked_in: draw_cursor,
                    clicks_unknown: !clicks_visible(),
                    own_keys,
                },
            )?;
            let sources = Sources {
                screen: ScreenSource {
                    display_index: options.display_index,
                    display_count,
                    display: full,
                    area,
                    fps,
                    draw_cursor,
                    cast,
                },
                camera: options.camera,
                mic: options.mic,
                system: options.system_audio,
            };
            match Take::start(&dir, sources, clock) {
                Ok(mut take) => {
                    warnings.append(&mut take.warnings);
                    Ok((take, tracker, warnings))
                }
                Err(error) => {
                    if let Some(tracker) = tracker {
                        tracker.stop_on_drop();
                    }
                    std::fs::remove_dir_all(&dir).ok();
                    Err(error)
                }
            }
        }
    })
    .await;
    let (take, tracker, notices) = opened?;
    let id = file_name(&dir);
    Ok(ActiveTake { id, dir, area, whole_screen, take, tracker, banked_ms: 0.0, since: Some(Instant::now()), notices })
}

/// Photograph the chosen part of the screen and open it in the editor.
#[tauri::command]
pub async fn take_picture(
    app: AppHandle,
    state: State<'_, RecordingState>,
    options: RecordOptions,
) -> Result<(), String> {
    if !matches!(*state.phase.lock().unwrap(), Phase::Idle) {
        return Err("a recording is in progress".into());
    }
    let target = target(&app, &options).await?;
    hide_windows(&app);
    close_prompter(&app);
    let dir = paths::new_project_dir(&app).map_err(|e| e.to_string())?;
    let id = file_name(&dir);
    let source = ScreenSource {
        display_index: options.display_index,
        display_count: target.displays.len(),
        display: target.full,
        area: target.area,
        fps: 30,
        draw_cursor: false,
        cast: target.cast,
    };
    let taken = blocking({
        let dir = dir.clone();
        move || {
            std::thread::sleep(HIDE_DELAY);
            let picture = dir.join("screenshot.png");
            crate::capture::still::take(&source, &picture)?;
            crate::import::import(&dir, &picture, &Default::default(), |_| {})?;
            // The folder's date is a better name than the file's.
            let mut edit = crate::edit::Edit::load(&dir);
            edit.name = chrono::Local::now().format("Screenshot %d %b %Y, %H:%M").to_string();
            edit.save(&dir)
        }
    })
    .await;
    let opened = match taken {
        Ok(()) => {
            show_projects_again(&app);
            crate::commands::editor::open_editor(app.clone(), id).await
        }
        Err(error) => {
            std::fs::remove_dir_all(&dir).ok();
            Err(error)
        }
    };
    if opened.is_err() {
        bring_back(&app);
    }
    opened
}

/// Its script is saved, so nothing is lost.
pub fn close_prompter(app: &AppHandle) {
    if let Some(prompter) = app.get_webview_window(PROMPTER_LABEL) {
        let _ = prompter.close();
    }
}

/// Open the teleprompter, or close it when it is open.
#[tauri::command]
pub async fn toggle_prompter(app: AppHandle) -> Result<(), String> {
    if let Some(open) = app.get_webview_window(PROMPTER_LABEL) {
        return open.close().map_err(|e| e.to_string());
    }
    let mut builder =
        WebviewWindowBuilder::new(&app, PROMPTER_LABEL, WebviewUrl::App("index.html?prompter=1".into()))
            .title("Revate — Teleprompter")
            .inner_size(560.0, 300.0)
            .min_inner_size(320.0, 180.0)
            .decorations(false)
            .always_on_top(true)
            // Leaves it out of the video on macOS and Windows.
            .content_protected(true);
    // Under the webcam, so reading looks like looking at the audience.
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let scale = monitor.scale_factor();
        let left = monitor.position().x as f64 / scale;
        let top = monitor.position().y as f64 / scale;
        let width = monitor.size().width as f64 / scale;
        builder = builder.position(left + (width - 560.0) / 2.0, top + 32.0);
    }
    builder.build().map(|_| ()).map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingStatus {
    /// `idle`, `starting`, `recording`, `paused` or `finishing`.
    pub phase: &'static str,
    pub elapsed_ms: f64,
    pub mic_level: f32,
    /// The pen is out.
    pub drawing: bool,
    /// The screen capture ended without being asked to.
    pub failed: bool,
}

#[tauri::command]
pub fn recording_status(app: AppHandle, state: State<'_, RecordingState>) -> RecordingStatus {
    let drawing = app.get_webview_window(DRAWING_LABEL).is_some();
    let mut status = RecordingStatus { phase: "idle", elapsed_ms: 0.0, mic_level: 0.0, drawing, failed: false };
    // `try_lock`: pausing holds the lock while files close, and polling the
    // status must never make the window wait for that.
    let Ok(mut phase) = state.phase.try_lock() else {
        status.phase = "finishing";
        return status;
    };
    match &mut *phase {
        Phase::Idle => {}
        Phase::Starting => status.phase = "starting",
        Phase::Finishing => status.phase = "finishing",
        Phase::Recording(active) => {
            status.phase = if active.since.is_some() { "recording" } else { "paused" };
            status.elapsed_ms = active.elapsed_ms();
            status.mic_level = active.take.mic_level();
            status.failed = active.take.has_failed();
        }
    }
    status
}

/// Pause or resume, whichever applies.
#[tauri::command]
pub async fn toggle_pause(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    let paused = blocking(move || {
        let state = handle.state::<RecordingState>();
        let mut phase = state.phase.lock().unwrap();
        let Phase::Recording(active) = &mut *phase else {
            anyhow::bail!("nothing is being recorded");
        };
        if active.since.is_some() {
            active.banked_ms = active.elapsed_ms();
            active.since = None;
            if let Some(tracker) = &active.tracker {
                tracker.set_paused(true);
            }
            active.take.pause()?;
            Ok(true)
        } else {
            if let Some(tracker) = &active.tracker {
                tracker.set_paused(false);
            }
            active.take.resume()?;
            active.since = Some(Instant::now());
            Ok(false)
        }
    })
    .await?;
    announce(&app, if paused { "paused" } else { "recording" });
    Ok(())
}

/// Leave a marker the editor shows on its timeline.
#[tauri::command]
pub fn mark_moment(app: AppHandle, state: State<'_, RecordingState>) {
    if let Phase::Recording(active) = &*state.phase.lock().unwrap() {
        if let Some(tracker) = &active.tracker {
            tracker.mark();
            let _ = app.emit(MARKED_EVENT, ());
        }
    }
}

/// Whether a see-through window can be laid over the recording. Wayland does not
/// let an app place one.
#[tauri::command]
pub fn can_draw() -> bool {
    #[cfg(target_os = "linux")]
    return !platform::is_wayland() && windows::is_composited();
    #[cfg(not(target_os = "linux"))]
    true
}

/// Take the pen out, or put it away. The window lies over the recorded area and
/// is recorded with it.
#[tauri::command]
pub async fn toggle_drawing(app: AppHandle, state: State<'_, RecordingState>) -> Result<(), String> {
    if app.get_webview_window(DRAWING_LABEL).is_some() {
        close_drawing(&app);
        return Ok(());
    }
    if !can_draw() {
        return Err("drawing on the screen is not possible on this desktop".into());
    }
    let area = match &*state.phase.lock().unwrap() {
        Phase::Recording(active) => active.area,
        _ => return Err("nothing is being recorded".into()),
    };
    let window = WebviewWindowBuilder::new(&app, DRAWING_LABEL, WebviewUrl::App("index.html?drawing=1".into()))
        .title("Revate — Drawing")
        .decorations(false)
        .transparent(true)
        .shadow(false)
        // GTK gives windows that cannot be resized a size of their own.
        .resizable(cfg!(target_os = "linux"))
        .always_on_top(true)
        .skip_taskbar(true)
        .accept_first_mouse(true)
        .visible(false)
        .build()
        .map_err(|e| e.to_string())?;
    let at = tauri::PhysicalPosition::new(area.x, area.y);
    let _ = window.set_position(at);
    let _ = window.set_size(tauri::PhysicalSize::new(area.width, area.height));
    let _ = window.show();
    // Moving to a screen with another scale can change the size, and some
    // desktops place a window only once it is shown.
    let _ = window.set_position(at);
    let _ = window.set_size(tauri::PhysicalSize::new(area.width, area.height));
    let _ = window.set_focus();
    crate::input::tracker::set_drawing(true);
    Ok(())
}

fn close_drawing(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(DRAWING_LABEL) {
        let _ = window.close();
    }
}

/// Keeps the control bar in reach, and the clicks counted once drawing ends.
pub fn drawing_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    if window.label() != DRAWING_LABEL {
        return;
    }
    match event {
        tauri::WindowEvent::Destroyed => crate::input::tracker::set_drawing(false),
        // The window in use rises above the bar; setting this again lifts it back.
        tauri::WindowEvent::Focused(true) => {
            if let Some(bar) = window.app_handle().get_webview_window(CONTROLS_LABEL) {
                let _ = bar.set_always_on_top(false);
                let _ = bar.set_always_on_top(true);
            }
        }
        _ => {}
    }
}

fn take_active(state: &RecordingState) -> Result<ActiveTake, String> {
    let mut phase = state.phase.lock().unwrap();
    match std::mem::replace(&mut *phase, Phase::Finishing) {
        Phase::Recording(active) => Ok(*active),
        other => {
            *phase = other;
            Err("nothing is being recorded".into())
        }
    }
}

/// Finish the take and hand it to the editor.
///
/// The window that asked is the control bar, which closes as part of this, so
/// the next step has to start here and not in its reply.
#[tauri::command]
pub async fn stop_recording(app: AppHandle, state: State<'_, RecordingState>) -> Result<(), String> {
    let mut active = take_active(&state)?;
    close_drawing(&app);
    announce(&app, "finishing");
    let result = blocking(move || {
        let stopped = active.take.stop();
        if let Some(tracker) = active.tracker.take() {
            let _ = tracker.stop();
        }
        active.notices.append(&mut active.take.warnings);
        if let Err(error) = &stopped {
            active.notices.push(format!("The last part may be missing: {error:#}"));
        }
        finish(&active.dir)?;
        if !active.notices.is_empty() {
            let _ = std::fs::write(active.dir.join(NOTICES_FILE), serde_json::to_vec(&active.notices)?);
        }
        Ok(active.id)
    })
    .await;
    *state.phase.lock().unwrap() = Phase::Idle;
    let opened = match result {
        Ok(id) => {
            show_projects_again(&app);
            crate::commands::editor::open_editor(app.clone(), id).await
        }
        Err(error) => Err(error),
    };
    if let Err(error) = &opened {
        bring_back(&app);
        complain(&app, format!("The recording could not be finished: {error}"));
    }
    state.hidden.lock().unwrap().clear();
    close_controls(&app);
    announce(&app, "idle");
    opened
}

/// Throw the current take away.
#[tauri::command]
pub async fn cancel_recording(app: AppHandle, state: State<'_, RecordingState>) -> Result<(), String> {
    let mut active = take_active(&state)?;
    close_drawing(&app);
    let result = blocking(move || {
        let _ = active.take.stop();
        if let Some(tracker) = active.tracker.take() {
            let _ = tracker.stop();
        }
        std::fs::remove_dir_all(&active.dir)?;
        Ok(())
    })
    .await;
    *state.phase.lock().unwrap() = Phase::Idle;
    bring_back(&app);
    close_controls(&app);
    announce(&app, "idle");
    result
}

/// Tell every window and the tray icon.
fn announce(app: &AppHandle, phase: &str) {
    let _ = app.emit(RECORDING_EVENT, phase);
    crate::tray::refresh(app, phase);
}

pub fn is_recording(app: &AppHandle) -> bool {
    matches!(*app.state::<RecordingState>().phase.lock().unwrap(), Phase::Recording(_))
}

pub fn is_busy(app: &AppHandle) -> bool {
    !matches!(*app.state::<RecordingState>().phase.lock().unwrap(), Phase::Idle)
}

/// Put Revate's own windows away, so that they are not in the picture.
fn hide_windows(app: &AppHandle) {
    let mut hidden = Vec::new();
    for label in [MAIN_LABEL, "editor", "projects"] {
        let Some(window) = app.get_webview_window(label) else { continue };
        if window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false) && window.hide().is_ok() {
            hidden.push(label.to_string());
        }
    }
    *app.state::<RecordingState>().hidden.lock().unwrap() = hidden;
}

/// Show again what [`hide_windows`] put away.
fn bring_back(app: &AppHandle) {
    let hidden = std::mem::take(&mut *app.state::<RecordingState>().hidden.lock().unwrap());
    for window in hidden.iter().filter_map(|label| app.get_webview_window(label)) {
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// The editor takes the place of the other windows, but not of this one.
fn show_projects_again(app: &AppHandle) {
    let hidden = app.state::<RecordingState>().hidden.lock().unwrap().iter().any(|label| label == "projects");
    if let (true, Some(window)) = (hidden, app.get_webview_window("projects")) {
        let _ = window.show();
    }
}

/// Tell the user in the recorder window, opening it if needed.
pub fn complain(app: &AppHandle, notice: String) {
    *app.state::<RecordingState>().notice.lock().unwrap() = Some(notice);
    if let Err(error) = crate::commands::editor::open_recorder(app) {
        eprintln!("[recording] no window could be opened: {error}");
    }
    let _ = app.emit(NOTICE_EVENT, ());
}

/// What [`complain`] left for the window that asks first.
#[tauri::command]
pub fn take_notice(state: State<'_, RecordingState>) -> Option<String> {
    state.notice.lock().unwrap().take()
}

/// Remember what the recorder is set to, for the tray and shortcuts.
#[tauri::command]
pub fn remember_choice(state: State<'_, RecordingState>, options: Option<RecordOptions>) {
    *state.choice.lock().unwrap() = Some(options);
}

/// Record or take a screenshot with what was last chosen, without a window.
pub async fn start_quickly(app: &AppHandle, picture: bool) -> Result<(), String> {
    if is_busy(app) {
        return Ok(());
    }
    let state = app.state::<RecordingState>();
    let asked = Instant::now();
    let choice = loop {
        let choice = state.choice.lock().unwrap().clone();
        match choice {
            Some(choice) => break choice,
            None if asked.elapsed() > crate::tray::PATIENCE => break None,
            None => blocking(|| Ok(std::thread::sleep(Duration::from_millis(100)))).await?,
        }
    };
    let mut options = choice.ok_or("Choose what to record first")?;
    // What has been unplugged since is left out, as in the recorder.
    let wanted = (options.mic.take(), options.system_audio.take(), options.camera.take());
    (options.mic, options.system_audio, options.camera) = blocking(move || {
        let mic = wanted.0.filter(|id| audio::microphones().is_ok_and(|all| all.contains(id)));
        let system = wanted.1.filter(|id| audio::system_sources().iter().any(|(other, _)| other == id));
        let camera = wanted.2.filter(|id| camera::list().iter().any(|other| other.id == *id));
        Ok((mic, system, camera))
    })
    .await?;
    if platform::is_wayland() {
        share_screen(app.state(), options.window).await?;
    }
    if picture {
        take_picture(app.clone(), app.state(), options).await
    } else {
        start_recording(app.clone(), app.state(), options).await
    }
}

/// End the app, keeping what is being recorded.
pub fn quit(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Ok(mut active) = take_active(&app.state()) {
            announce(&app, "finishing");
            let _ = blocking(move || {
                let _ = active.take.stop();
                if let Some(tracker) = active.tracker.take() {
                    let _ = tracker.stop();
                }
                finish(&active.dir)
            })
            .await;
        }
        app.exit(0);
    });
}

/// Open the small floating bar that stands in for the recorder window.
///
/// macOS and Windows leave it out of the video. Linux has no way to ask for
/// that, so there it moves clear of the recorded area or, when everything is
/// being recorded, starts minimised.
fn show_controls(app: &AppHandle, recorded: PixelRect, shortcuts: bool, whole_screen: bool) {
    let builder = WebviewWindowBuilder::new(app, CONTROLS_LABEL, WebviewUrl::App("index.html?controls=1".into()))
        .title("Revate — Recording")
        .inner_size(BAR.0, BAR.1)
        .decorations(false)
        // GTK gives windows that cannot be resized a minimum of 200 pixels.
        .resizable(cfg!(target_os = "linux"))
        .always_on_top(true)
        .skip_taskbar(!cfg!(target_os = "linux"))
        .shadow(false)
        .transparent(true)
        .visible(false)
        .content_protected(true);
    let window = match builder.build() {
        Ok(window) => window,
        Err(error) => {
            eprintln!("[recording] the control bar could not open: {error}");
            // Something on screen has to be able to stop the recording.
            let _ = crate::commands::editor::open_recorder(app);
            return;
        }
    };
    let place = |m: &tauri::Monitor| {
        let area = PixelRect::new(m.position().x, m.position().y, m.size().width, m.size().height);
        (area, m.scale_factor())
    };
    let monitors: Vec<_> = app.available_monitors().unwrap_or_default().iter().map(place).collect();
    let clear = bar_position(&monitors, recorded);
    if let Some((x, y)) = clear.or_else(|| monitors.first().map(|&(m, scale)| bar_spots(m, scale)[0])) {
        let _ = window.set_position(tauri::PhysicalPosition::new(x, y));
    }
    let _ = window.show();
    // Without the shortcut the bar is the only way to stop, so it stays.
    // Wayland places windows itself, but its own sharing menu can stop, too.
    let in_the_way = if platform::is_wayland() { whole_screen } else { clear.is_none() && shortcuts };
    if cfg!(target_os = "linux") && in_the_way {
        let _ = window.minimize();
    }
}

/// Bottom and top centre of a display, for a bar's top left corner.
fn bar_spots(display: PixelRect, scale: f64) -> [(i32, i32); 2] {
    let (w, h, gap) = ((BAR.0 * scale) as i32, (BAR.1 * scale) as i32, (56.0 * scale) as i32);
    let x = display.x + (display.width as i32 - w) / 2;
    [(x, display.y + display.height as i32 - h - gap), (x, display.y + gap)]
}

/// A place for the bar that does not touch the recorded area, if there is one.
fn bar_position(displays: &[(PixelRect, f64)], recorded: PixelRect) -> Option<(i32, i32)> {
    displays.iter().flat_map(|&(d, scale)| bar_spots(d, scale).map(|spot| (spot, scale))).find_map(|((x, y), scale)| {
        let (w, h) = ((BAR.0 * scale) as i32, (BAR.1 * scale) as i32);
        let touches = x < recorded.x + recorded.width as i32
            && x + w > recorded.x
            && y < recorded.y + recorded.height as i32
            && y + h > recorded.y;
        (!touches).then_some((x, y))
    })
}

fn close_controls(app: &AppHandle) {
    crate::settings::listen(app, false);
    // The recorder may be hidden, and closing the last visible window would end
    // the app, so the caller opens the editor or the recorder around this.
    if let Some(window) = app.get_webview_window(CONTROLS_LABEL) {
        let _ = window.close();
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Run blocking work off the UI and async threads.
pub async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|e| format!("a background task failed: {e}"))?
        .map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_keeps_clear_of_the_recording() {
        let screen = (PixelRect::new(0, 0, 1920, 1080), 1.0);
        let second = (PixelRect::new(1920, 0, 1920, 1080), 1.0);
        assert_eq!(bar_position(&[screen], screen.0), None);
        assert!(bar_position(&[screen, second], screen.0).unwrap().0 > 1920);
        let lower_half = PixelRect::new(0, 540, 1920, 540);
        assert!(bar_position(&[screen], lower_half).unwrap().1 < 540);
    }
}
