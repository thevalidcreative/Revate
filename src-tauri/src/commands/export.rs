//! Saving finished work: videos, pictures, captions and guides.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};

use crate::ai::speech::to_srt;
use crate::commands::editor::{display_name, session_dir};
use crate::commands::recording::blocking;
use crate::edit::{Cue, Edit};
use crate::export::{export, screen_file, ExportSettings};
use crate::media::FrameSource;
use crate::render::Renderer;
use crate::timeline::Timeline;
use crate::trail::Trail;

/// `{ value, secondsLeft }` while a video is being written.
const PROGRESS_EVENT: &str = "export-progress";

#[derive(Default)]
pub struct ExportState {
    running: AtomicBool,
    cancel: Mutex<Arc<AtomicBool>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exported {
    pub path: String,
    pub bytes: u64,
}

/// A file name that works on every system.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '-' } else { c })
        .take(120)
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim().to_string();
    if cleaned.is_empty() { "Revate".into() } else { cleaned }
}

/// `<folder>/<name>.<extension>`, numbered rather than overwriting anything.
fn free_path(folder: &Path, name: &str, extension: &str) -> PathBuf {
    let name = safe_name(name);
    let end = if extension.is_empty() { String::new() } else { format!(".{extension}") };
    (1..)
        .map(|n| match n {
            1 => folder.join(format!("{name}{end}")),
            n => folder.join(format!("{name} {n}{end}")),
        })
        .find(|path| !path.exists())
        .unwrap_or_else(|| folder.join(name))
}

#[tauri::command]
pub async fn export_video(
    app: AppHandle,
    state: State<'_, ExportState>,
    id: String,
    edit: Edit,
    settings: ExportSettings,
    folder: String,
    name: String,
) -> Result<Exported, String> {
    let dir = session_dir(&app, &id)?;
    if state.running.swap(true, Ordering::SeqCst) {
        return Err("another export is still running".into());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    *state.cancel.lock().unwrap() = cancel.clone();
    let result = blocking(move || {
        let folder = PathBuf::from(folder);
        std::fs::create_dir_all(&folder)?;
        let path = free_path(&folder, &name, settings.format.extension());
        let started = Instant::now();
        let mut last = Instant::now();
        export(&dir, &edit, &settings, &path, &cancel, |value| {
            if last.elapsed().as_millis() < 100 && value < 1.0 {
                return;
            }
            last = Instant::now();
            let left = started.elapsed().as_secs_f64() / value.max(1e-6) * (1.0 - value);
            let _ = app.emit(PROGRESS_EVENT, serde_json::json!({ "value": value, "secondsLeft": left }));
        })?;
        let bytes = path.metadata()?.len();
        Ok(Exported { path: path.to_string_lossy().into_owned(), bytes })
    })
    .await;
    state.running.store(false, Ordering::SeqCst);
    result
}

#[tauri::command]
pub fn cancel_export(state: State<'_, ExportState>) {
    state.cancel.lock().unwrap().store(true, Ordering::Relaxed);
}

/// Save the frame at `time` as a full-size PNG.
#[tauri::command]
pub async fn save_picture(app: AppHandle, id: String, edit: Edit, time: f64, folder: String) -> Result<String, String> {
    let dir = session_dir(&app, &id)?;
    blocking(move || {
        let mut screen = FrameSource::open(&screen_file(&dir)?, None, 60.0)?;
        let camera = dir.join(crate::capture::session::CAMERA_FILE);
        let mut camera = camera.exists().then(|| FrameSource::open(&camera, None, 30.0)).transpose()?;
        let name = display_name(&edit, &id);
        let size = (screen.info.width, screen.info.height);
        let duration = screen.duration();
        let mut renderer = Renderer::new(&dir, edit, Trail::complete(&dir), size, duration, None, 60.0);
        let frame = renderer.frame(time, &mut screen, camera.as_mut())?;
        std::fs::create_dir_all(&folder)?;
        let path = free_path(Path::new(&folder), &name, "png");
        image::save_buffer(&path, &frame.data, frame.width, frame.height, image::ColorType::Rgba8)?;
        Ok(path.to_string_lossy().into_owned())
    })
    .await
}

/// Save the captions as an SRT file that matches the finished video.
#[tauri::command]
pub async fn save_captions(app: AppHandle, id: String, edit: Edit, folder: String) -> Result<String, String> {
    let dir = session_dir(&app, &id)?;
    blocking(move || {
        let duration = crate::utils::ffprobe::probe(&screen_file(&dir)?)?.duration_ms as f64 / 1000.0;
        let edit = edit.sanitized(duration);
        let timeline = Timeline::new(&edit.clips);
        let cues: Vec<Cue> = edit
            .captions
            .cues
            .iter()
            .filter_map(|cue| {
                let spans = timeline.output_spans(cue.start, cue.end);
                let (start, end) = (spans.first()?.0, spans.last()?.1);
                Some(Cue { start, end, text: cue.text.clone() })
            })
            .collect();
        if cues.is_empty() {
            anyhow::bail!("there are no captions yet");
        }
        std::fs::create_dir_all(&folder)?;
        let path = free_path(Path::new(&folder), &display_name(&edit, &id), "srt");
        std::fs::write(&path, to_srt(&cues))?;
        Ok(path.to_string_lossy().into_owned())
    })
    .await
}

/// Save a written guide with one picture per click.
#[tauri::command]
pub async fn save_guide(app: AppHandle, id: String, edit: Edit, folder: String) -> Result<String, String> {
    let dir = session_dir(&app, &id)?;
    blocking(move || {
        let name = display_name(&edit, &id);
        let target = free_path(Path::new(&folder), &format!("{name} guide"), "");
        Ok(crate::guide::write(&dir, &edit, &name, &target)?.to_string_lossy().into_owned())
    })
    .await
}

/// Save the page scrolled through in the recording as one tall PNG.
#[tauri::command]
pub async fn save_scroll(
    app: AppHandle,
    state: State<'_, ExportState>,
    id: String,
    edit: Edit,
    folder: String,
) -> Result<String, String> {
    let dir = session_dir(&app, &id)?;
    let cancel = Arc::new(AtomicBool::new(false));
    *state.cancel.lock().unwrap() = cancel.clone();
    blocking(move || {
        let mut last = Instant::now();
        let picture = crate::scroll::stitch(&screen_file(&dir)?, &edit, &cancel, |value| {
            if last.elapsed().as_millis() >= 100 {
                last = Instant::now();
                let _ = app.emit(PROGRESS_EVENT, serde_json::json!({ "value": value, "secondsLeft": 0 }));
            }
        })?;
        std::fs::create_dir_all(&folder)?;
        let path = free_path(Path::new(&folder), &format!("{} page", display_name(&edit, &id)), "png");
        image::save_buffer(&path, &picture.data, picture.width, picture.height, image::ColorType::Rgba8)?;
        Ok(path.to_string_lossy().into_owned())
    })
    .await
}

/// Save a web page the viewer clicks through.
#[tauri::command]
pub async fn save_demo(app: AppHandle, id: String, edit: Edit, folder: String) -> Result<String, String> {
    let dir = session_dir(&app, &id)?;
    blocking(move || {
        let name = display_name(&edit, &id);
        let target = free_path(Path::new(&folder), &format!("{name} demo"), "");
        Ok(crate::guide::write_demo(&dir, &edit, &name, &target)?.to_string_lossy().into_owned())
    })
    .await
}

/// Show a saved file in the system's file browser.
#[tauri::command]
pub async fn show_in_folder(path: String) -> Result<(), String> {
    let path = PathBuf::from(path);
    if !path.exists() {
        return Err("that file was moved or deleted".into());
    }
    let mut cmd;
    if cfg!(target_os = "macos") {
        cmd = Command::new("open");
        cmd.arg("-R").arg(&path);
    } else if cfg!(target_os = "windows") {
        cmd = Command::new("explorer");
        cmd.arg(format!("/select,{}", path.display()));
    } else {
        cmd = Command::new("xdg-open");
        cmd.arg(path.parent().unwrap_or(&path));
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("the folder could not be opened: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_and_nothing_is_overwritten() {
        assert_eq!(safe_name("a/b: c?"), "a-b- c-");
        assert_eq!(safe_name("..."), "Revate");
        let dir = std::env::temp_dir().join(format!("revate-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Demo.mp4"), b"x").unwrap();
        assert_eq!(free_path(&dir, "Demo", "mp4"), dir.join("Demo 2.mp4"));
        std::fs::remove_dir_all(dir).ok();
    }
}
