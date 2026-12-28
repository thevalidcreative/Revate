//! The editor window: opening a project, live preview, and the assistants.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::ai::{activity, reader, secrets, speech, voice};
use crate::ai::{ensure, SPEECH_BALANCED, SPEECH_BEST, SPEECH_FAST, TEXT_FINDER, TEXT_READER};
use crate::audio::mix::{has_sound, mix};
use crate::capture::session::{CAMERA_FILE, MIC_FILE, SYSTEM_FILE};
use crate::commands::recording::{blocking, NOTICES_FILE};
use crate::edit::{Clip, Cue, Edit, Overlay, Zoom};
use crate::export::screen_file;
use crate::media::FrameSource;
use crate::plan::plan_pace;
use crate::render::{active_zooms, Renderer};
use crate::trail::Trail;
use crate::utils::paths;

const EDITOR_LABEL: &str = "editor";
const MAIN_LABEL: &str = "main";
/// Progress of an assistant: `{ task, phase, value }`.
const TASK_EVENT: &str = "task-progress";
const PREVIEW_FPS: f64 = 60.0;

struct Preview {
    id: String,
    dir: PathBuf,
    screen: FrameSource,
    camera: Option<FrameSource>,
    trail: Trail,
    short_side: u32,
    renderer: Renderer,
}

#[derive(Default)]
pub struct EditorState {
    preview: Arc<Mutex<Option<Preview>>>,
    /// Set to stop whichever assistant is running.
    cancel: Mutex<Arc<AtomicBool>>,
    revision: AtomicU64,
}

/// Resolve `<projects>/<id>`. The id becomes part of a path, so it must be a
/// single plain folder name.
pub fn session_dir(app: &AppHandle, id: &str) -> Result<PathBuf, String> {
    let plain = !id.is_empty()
        && id.len() <= 200
        && !id.starts_with('.')
        && !id.chars().any(|c| matches!(c, '/' | '\\' | ':') || c.is_control());
    if !plain {
        return Err("invalid project".into());
    }
    let dir = paths::projects_dir(app).map_err(|e| e.to_string())?.join(id);
    dir.is_dir().then_some(dir).ok_or_else(|| "that project does not exist any more".into())
}

/// Everything the editor shows about a project.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectData {
    pub id: String,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Length of the recording, in seconds.
    pub duration: f64,
    pub has_mic: bool,
    pub has_system: bool,
    pub has_camera: bool,
    pub has_sound: bool,
    pub has_pointer: bool,
    pub clicks: Vec<f64>,
    pub markers: Vec<f64>,
    pub edit: Edit,
    pub default_folder: String,
    /// Problems during recording, shown once.
    pub notices: Vec<String>,
}

/// What an edit works out to.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditResult {
    /// The edit after cleaning, which is what was saved.
    pub edit: Edit,
    /// Length of the finished video, in seconds.
    pub duration: f64,
    /// Preview canvas, in pixels.
    pub width: u32,
    pub height: u32,
    pub zooms: Vec<Zoom>,
}

#[tauri::command]
pub async fn open_project(
    app: AppHandle,
    state: State<'_, EditorState>,
    id: String,
    preview_size: u32,
) -> Result<ProjectData, String> {
    let dir = session_dir(&app, &id)?;
    let slot = state.preview.clone();
    let default_folder = app.path().video_dir().or_else(|_| app.path().home_dir()).unwrap_or_else(|_| dir.clone());
    blocking(move || {
        let edit = Edit::load(&dir);
        let screen = FrameSource::open(&screen_file(&dir)?, Some(1920), PREVIEW_FPS)?;
        let camera_file = dir.join(CAMERA_FILE);
        let camera = camera_file
            .exists()
            .then(|| FrameSource::open(&camera_file, Some(640), 30.0))
            .transpose()?;
        let trail = Trail::load(&dir);
        let size = (screen.info.width, screen.info.height);
        let duration = screen.duration();
        let edit = edit.sanitized(duration);
        let short_side = preview_size.clamp(240, 1440);
        let renderer =
            Renderer::new(&dir, edit.clone(), trail.clone(), size, duration, Some(short_side), PREVIEW_FPS);
        let notices_file = dir.join(NOTICES_FILE);
        let notices =
            std::fs::read(&notices_file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        std::fs::remove_file(notices_file).ok();
        let data = ProjectData {
            name: display_name(&edit, &id),
            id: id.clone(),
            width: size.0,
            height: size.1,
            duration,
            has_mic: dir.join(MIC_FILE).exists(),
            has_system: dir.join(SYSTEM_FILE).exists(),
            has_camera: camera.is_some(),
            has_sound: has_sound(&dir),
            has_pointer: trail.has_pointer(),
            clicks: trail.clicks.iter().map(|c| c.t).collect(),
            markers: trail.markers.clone(),
            edit,
            default_folder: default_folder.to_string_lossy().into_owned(),
            notices,
        };
        *slot.lock().unwrap() = Some(Preview { id, dir, screen, camera, trail, short_side, renderer });
        Ok(data)
    })
    .await
}

pub fn display_name(edit: &Edit, id: &str) -> String {
    if !edit.name.is_empty() {
        return edit.name.clone();
    }
    // `rec-<unix seconds>-<millis>` becomes a date people can read.
    let seconds = id.strip_prefix("rec-").and_then(|r| r.split('-').next()).and_then(|s| s.parse().ok());
    match seconds.and_then(|s| chrono::DateTime::from_timestamp(s, 0)) {
        Some(time) => time.with_timezone(&chrono::Local).format("Recording %d %b %Y, %H:%M").to_string(),
        None => id.to_string(),
    }
}

/// Run with the open project, off the UI thread.
async fn with_preview<T: Send + 'static>(
    state: &EditorState,
    id: String,
    work: impl FnOnce(&mut Preview) -> anyhow::Result<T> + Send + 'static,
) -> Result<T, String> {
    let slot = state.preview.clone();
    blocking(move || {
        let mut slot = slot.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match slot.as_mut().filter(|p| p.id == id) {
            Some(preview) => work(preview),
            None => anyhow::bail!("this project is not open"),
        }
    })
    .await
}

/// Look at what each click was on. Returns whether zooms may have changed, in
/// which case the edit needs applying again.
#[tauri::command]
pub async fn look_at_clicks(app: AppHandle, state: State<'_, EditorState>, id: String) -> Result<bool, String> {
    let dir = session_dir(&app, &id)?;
    let folder = dir.clone();
    if !blocking(move || crate::target::ensure(&folder)).await? {
        return Ok(false);
    }
    with_preview(&state, id, move |preview| {
        preview.trail = Trail::load(&dir);
        Ok(true)
    })
    .await
}

/// Make the preview use an edit, and save it unless it is only a trial.
#[tauri::command]
pub async fn set_edit(state: State<'_, EditorState>, id: String, edit: Edit, save: bool) -> Result<EditResult, String> {
    with_preview(&state, id, move |preview| {
        let duration = preview.screen.duration();
        let edit = edit.sanitized(duration);
        if save {
            edit.save(&preview.dir)?;
        }
        preview.renderer = Renderer::new(
            &preview.dir,
            edit.clone(),
            preview.trail.clone(),
            (preview.screen.info.width, preview.screen.info.height),
            duration,
            Some(preview.short_side),
            PREVIEW_FPS,
        );
        Ok(EditResult {
            zooms: active_zooms(&edit, &preview.trail, duration),
            edit,
            duration: preview.renderer.duration(),
            width: preview.renderer.layout.width,
            height: preview.renderer.layout.height,
        })
    })
    .await
}

/// One finished frame, little-endian: width and height (u32), where the
/// recording sits on it (x, y, width, height as f32), then RGBA.
#[tauri::command]
pub async fn preview_frame(
    state: State<'_, EditorState>,
    id: String,
    time: f64,
) -> Result<tauri::ipc::Response, String> {
    let bytes = with_preview(&state, id, move |preview| {
        let time = if time.is_finite() { time.clamp(0.0, preview.renderer.duration()) } else { 0.0 };
        let frame = preview.renderer.frame(time, &mut preview.screen, preview.camera.as_mut())?;
        let mut out = Vec::with_capacity(frame.data.len() + 24);
        out.extend(frame.width.to_le_bytes());
        out.extend(frame.height.to_le_bytes());
        let screen = preview.renderer.screen_rect(time);
        for value in [screen.x, screen.y, screen.w, screen.h] {
            out.extend((value as f32).to_le_bytes());
        }
        out.extend(frame.data);
        Ok(out)
    })
    .await?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Mix the sound for the saved edit. Returns a file, or nothing when silent.
#[tauri::command]
pub async fn preview_sound(state: State<'_, EditorState>, id: String) -> Result<Option<String>, String> {
    let (dir, edit, timeline, trail) = with_preview(&state, id, |preview| {
        let timeline = preview.renderer.timeline.clone();
        Ok((preview.dir.clone(), Edit::load(&preview.dir), timeline, preview.trail.clone()))
    })
    .await?;
    let revision = state.revision.fetch_add(1, Ordering::Relaxed);
    blocking(move || {
        // A new name each time, or the player would keep the old sound.
        let path = dir.join(format!("preview-{}-{revision}.wav", std::process::id()));
        let made = mix(&dir, &edit, &timeline, &trail, &path)?;
        remove_previews(&dir, Some(&path));
        Ok(made.then(|| path.to_string_lossy().into_owned()))
    })
    .await
}

fn remove_previews(dir: &Path, keep: Option<&Path>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("preview-") && name.ends_with(".wav") && Some(entry.path().as_path()) != keep {
            std::fs::remove_file(entry.path()).ok();
        }
    }
}

/// Loudness over the recording, for drawing on the timeline.
#[tauri::command]
pub async fn waveform(app: AppHandle, id: String) -> Result<Vec<f32>, String> {
    let dir = session_dir(&app, &id)?;
    blocking(move || {
        let track = [MIC_FILE, SYSTEM_FILE, "final.mp4"].iter().map(|n| dir.join(n)).find(|p| p.exists());
        track.map_or(Ok(Vec::new()), |path| activity::loudness(&path, 0.05))
    })
    .await
}

pub fn task(state: &EditorState) -> Arc<AtomicBool> {
    let mut slot = state.cancel.lock().unwrap();
    slot.store(true, Ordering::Relaxed);
    *slot = Arc::new(AtomicBool::new(false));
    slot.clone()
}

#[tauri::command]
pub fn cancel_task(state: State<'_, EditorState>) {
    state.cancel.lock().unwrap().store(true, Ordering::Relaxed);
}

pub fn report(app: &AppHandle, name: &'static str, phase: &'static str) -> impl FnMut(f64) + 'static {
    let app = app.clone();
    let mut last = -1.0;
    move |value: f64| {
        // Whole percents are plenty; every event crosses into the window.
        if value - last >= 0.01 || value >= 1.0 {
            last = value;
            let _ = app.emit(TASK_EVENT, serde_json::json!({ "task": name, "phase": phase, "value": value }));
        }
    }
}

fn models_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("models"))
}

/// Clips that speed through waiting, long typing and dead air.
#[tauri::command]
pub async fn suggest_pace(app: AppHandle, id: String) -> Result<Vec<Clip>, String> {
    let dir = session_dir(&app, &id)?;
    blocking(move || {
        let video = screen_file(&dir)?;
        let voice = dir.join(MIC_FILE);
        let found = activity::analyze(&video, voice.exists().then_some(voice.as_path()))?;
        let duration = crate::utils::ffprobe::probe(&video)?.duration_ms as f64 / 1000.0;
        Ok(plan_pace(&Trail::load(&dir), &found, duration))
    })
    .await
}

#[tauri::command]
pub async fn make_captions(
    app: AppHandle,
    state: State<'_, EditorState>,
    id: String,
    model: String,
    language: Option<String>,
    translate: bool,
) -> Result<Vec<Cue>, String> {
    let dir = session_dir(&app, &id)?;
    let models = models_dir(&app)?;
    let cancel = task(&state);
    blocking(move || {
        let audio = [MIC_FILE, SYSTEM_FILE, "final.mp4"].iter().map(|n| dir.join(n)).find(|p| p.exists());
        let Some(audio) = audio else { anyhow::bail!("this recording has no sound to write captions from") };
        let model = match model.as_str() {
            "fast" => SPEECH_FAST,
            "best" => SPEECH_BEST,
            _ => SPEECH_BALANCED,
        };
        let model = ensure(&model, &models, &cancel, report(&app, "captions", "download"))?;
        let progress = report(&app, "captions", "work");
        speech::transcribe(&model, &audio, language.as_deref(), translate, cancel, progress)
    })
    .await
}

#[tauri::command]
pub async fn find_secrets(
    app: AppHandle,
    state: State<'_, EditorState>,
    id: String,
    wanted: secrets::Wanted,
) -> Result<Vec<Overlay>, String> {
    let dir = session_dir(&app, &id)?;
    let models = models_dir(&app)?;
    let cancel = task(&state);
    blocking(move || {
        let finder = ensure(&TEXT_FINDER, &models, &cancel, report(&app, "secrets", "download"))?;
        let reader = ensure(&TEXT_READER, &models, &cancel, report(&app, "secrets", "download"))?;
        let progress = report(&app, "secrets", "work");
        secrets::scan(&finder, &reader, &screen_file(&dir)?, wanted, &cancel, progress)
    })
    .await
}

/// Speak lines of text into the project, giving back one file for each.
#[tauri::command]
pub async fn speak(
    app: AppHandle,
    state: State<'_, EditorState>,
    id: String,
    lines: Vec<voice::Request>,
) -> Result<Vec<voice::Spoken>, String> {
    let dir = session_dir(&app, &id)?;
    let models = models_dir(&app)?;
    let cancel = task(&state);
    blocking(move || {
        let download = report(&app, "voiceover", "download");
        voice::narrate(&dir, &models, lines, &cancel, download, report(&app, "voiceover", "work"))
    })
    .await
}

/// Make a translated copy of a project, as it was last saved. Returns its ID.
#[tauri::command]
pub async fn translate_project(
    app: AppHandle,
    state: State<'_, EditorState>,
    id: String,
    wish: crate::dub::Wish,
) -> Result<String, String> {
    let dir = session_dir(&app, &id)?;
    let models = models_dir(&app)?;
    let out = paths::new_project_dir(&app).map_err(|e| e.to_string())?;
    let cancel = task(&state);
    blocking(move || {
        let download = report(&app, "translate", "download");
        let work = report(&app, "translate", "work");
        if let Err(error) = crate::dub::translate(&dir, &out, &models, &wish, &cancel, download, work) {
            std::fs::remove_dir_all(&out).ok();
            return Err(error);
        }
        Ok(crate::cli::id_of(&out))
    })
    .await
}

/// The text on screen at `time` in the finished video.
#[tauri::command]
pub async fn read_text(
    app: AppHandle,
    state: State<'_, EditorState>,
    id: String,
    edit: Edit,
    time: f64,
) -> Result<String, String> {
    let dir = session_dir(&app, &id)?;
    let models = models_dir(&app)?;
    let cancel = task(&state);
    blocking(move || {
        let finder = ensure(&TEXT_FINDER, &models, &cancel, report(&app, "text", "download"))?;
        let reader = ensure(&TEXT_READER, &models, &cancel, report(&app, "text", "download"))?;
        report(&app, "text", "work")(0.0);
        let mut screen = FrameSource::open(&screen_file(&dir)?, None, PREVIEW_FPS)?;
        let edit = edit.sanitized(screen.duration());
        let t = crate::timeline::Timeline::new(&edit.clips).to_source(time);
        let picture = crate::scroll::visible(screen.at(t)?, &edit, t);
        let lines = reader::lines(&reader::open(&finder, &reader)?, &picture)?;
        Ok(lines.iter().map(|line| line.to_string()).collect::<Vec<_>>().join("\n"))
    })
    .await
}

/// Copy a picture or music into the project. Returns its file name there.
#[tauri::command]
pub async fn add_file(app: AppHandle, id: String, path: String, kind: String) -> Result<String, String> {
    let dir = session_dir(&app, &id)?;
    blocking(move || crate::import::add_file(&dir, Path::new(&path), &kind)).await
}

fn presets_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("presets.json"))
}

/// Saved looks: an edit without anything tied to one recording.
#[tauri::command]
pub fn list_presets(app: AppHandle) -> Result<BTreeMap<String, Edit>, String> {
    let bytes = std::fs::read(presets_file(&app)?).unwrap_or_default();
    Ok(serde_json::from_slice(&bytes).unwrap_or_default())
}

/// Save a look under a name, or delete it when `edit` is missing.
#[tauri::command]
pub fn save_preset(app: AppHandle, name: String, edit: Option<Edit>) -> Result<BTreeMap<String, Edit>, String> {
    let mut presets = list_presets(app.clone())?;
    match edit {
        Some(mut edit) => {
            edit.name.clear();
            edit.clips.clear();
            edit.overlays.clear();
            edit.captions.cues.clear();
            edit.zoom.items.clear();
            edit.zoom.auto = true;
            edit.frame.crop = None;
            edit.frame.title.clear();
            edit.scenes.clear();
            edit.voiceover.clear();
            edit.audio.music = None;
            presets.insert(name.trim().chars().take(60).collect(), edit);
        }
        None => {
            presets.remove(&name);
        }
    }
    let path = presets_file(&app)?;
    let text = serde_json::to_vec_pretty(&presets).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| format!("the preset could not be saved: {e}"))?;
    Ok(presets)
}

/// Percent-encode everything but plain letters and digits.
fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => (b as char).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// Apply the title bar every Revate window shares.
pub fn chrome<'a, M: Manager<tauri::Wry>>(
    builder: WebviewWindowBuilder<'a, tauri::Wry, M>,
) -> WebviewWindowBuilder<'a, tauri::Wry, M> {
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Overlay).hidden_title(true);
    builder
}

/// Open a project in the editor window, then close the recorder.
#[tauri::command]
pub async fn open_editor(app: AppHandle, id: String) -> Result<(), String> {
    session_dir(&app, &id)?;
    let page = format!("index.html?editor=1&session={}", encode(&id));
    match app.get_webview_window(EDITOR_LABEL) {
        Some(window) => {
            // The label is taken until the old window is gone, so reuse it.
            let target = serde_json::to_string(&page.replace("index.html", "/index.html")).unwrap_or_default();
            window.eval(format!("window.location.replace({target})")).map_err(|e| e.to_string())?;
            // Hidden while it was being recorded.
            let _ = window.show();
            let _ = window.set_focus();
        }
        None => {
            let builder = WebviewWindowBuilder::new(&app, EDITOR_LABEL, WebviewUrl::App(page.into()))
                .title("Revate")
                .inner_size(1360.0, 860.0)
                .min_inner_size(1040.0, 680.0)
                .center();
            let window = chrome(builder).build().map_err(|e| e.to_string())?;
            let _ = window.set_focus();
        }
    }
    crate::commands::recording::close_prompter(&app);
    if let Some(main) = app.get_webview_window(MAIN_LABEL) {
        let _ = main.close();
    }
    Ok(())
}

/// Show the recorder, opening it if needed.
pub fn open_recorder(app: &AppHandle) -> Result<(), String> {
    match app.get_webview_window(MAIN_LABEL) {
        Some(main) => {
            let _ = main.show();
            let _ = main.set_focus();
        }
        None => {
            let builder = WebviewWindowBuilder::new(app, MAIN_LABEL, WebviewUrl::App("index.html".into()))
                .title("Revate")
                .inner_size(720.0, 700.0)
                .min_inner_size(720.0, 600.0)
                .center();
            chrome(builder).build().map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Go back to the recorder.
#[tauri::command]
pub async fn new_recording(app: AppHandle) -> Result<(), String> {
    open_recorder(&app)?;
    if let Some(editor) = app.get_webview_window(EDITOR_LABEL) {
        let _ = editor.close();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_survive_the_address_bar() {
        assert_eq!(encode("My demo & co"), "My%20demo%20%26%20co");
    }

    #[test]
    fn default_names_are_readable() {
        let name = display_name(&Edit::default(), "rec-1766900000-123");
        assert!(name.starts_with("Recording "), "{name}");
        let edit = Edit { name: "Launch".into(), ..Edit::default() };
        assert_eq!(display_name(&edit, "rec-1"), "Launch");
    }
}
