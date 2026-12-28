//! The library of recordings.

use std::path::Path;
use std::process::Stdio;

use rayon::prelude::*;
use serde::Serialize;
use tauri::{AppHandle, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::capture::session::{finish, is_unfinished};
use crate::commands::editor::{chrome, display_name, report, session_dir, task, EditorState};
use crate::commands::recording::blocking;
use crate::edit::Edit;
use crate::export::screen_file;
use crate::state::{Phase, RecordingState};
use crate::utils::{ffmpeg, ffprobe, paths};

const PROJECTS_LABEL: &str = "projects";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInfo {
    pub id: String,
    pub name: String,
    pub size_bytes: u64,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub thumb_path: Option<String>,
    pub modified_ms: u64,
}

fn folder_size(dir: &Path) -> u64 {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
}

fn thumbnail(dir: &Path, video: &Path) -> Option<String> {
    let thumb = dir.join("thumb.jpg");
    if !thumb.metadata().is_ok_and(|m| m.len() > 0) {
        ffmpeg::ffmpeg()
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(video)
            .args(["-frames:v", "1", "-vf", "scale=480:-2", "-q:v", "4"])
            .arg(&thumb)
            .stdin(Stdio::null())
            .status()
            .ok()?;
    }
    thumb.exists().then(|| thumb.to_string_lossy().into_owned())
}

fn describe(dir: &Path) -> Option<ProjectInfo> {
    let video = screen_file(dir).ok()?;
    let info = ffprobe::probe(&video).ok()?;
    let id = dir.file_name()?.to_string_lossy().into_owned();
    let modified = video.metadata().and_then(|m| m.modified()).ok()?;
    Some(ProjectInfo {
        name: display_name(&Edit::load(dir), &id),
        size_bytes: folder_size(dir),
        duration_ms: info.duration_ms,
        width: info.width,
        height: info.height,
        thumb_path: thumbnail(dir, &video),
        modified_ms: modified.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64,
        id,
    })
}

/// Every project, newest first. Recordings cut short by a crash are repaired on
/// the way, unless one is being made right now.
#[tauri::command]
pub async fn list_projects(app: AppHandle, state: State<'_, RecordingState>) -> Result<Vec<ProjectInfo>, String> {
    let root = paths::projects_dir(&app).map_err(|e| e.to_string())?;
    let idle = matches!(*state.phase.lock().unwrap(), Phase::Idle);
    blocking(move || {
        let dirs: Vec<_> = std::fs::read_dir(root)?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
        let mut projects: Vec<ProjectInfo> = dirs
            .par_iter()
            .filter_map(|dir| {
                if idle && is_unfinished(dir) {
                    if let Err(error) = finish(dir) {
                        eprintln!("[projects] {} could not be repaired: {error:#}", dir.display());
                    }
                }
                describe(dir)
            })
            .collect();
        projects.sort_by_key(|p| std::cmp::Reverse(p.modified_ms));
        Ok(projects)
    })
    .await
}

#[tauri::command]
pub async fn rename_project(app: AppHandle, id: String, name: String) -> Result<(), String> {
    let dir = session_dir(&app, &id)?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 120 {
        return Err("use a name between 1 and 120 characters".into());
    }
    let mut edit = Edit::load(&dir);
    edit.name = name.to_string();
    edit.save(&dir).map_err(|e| format!("{e:#}"))
}

#[tauri::command]
pub async fn delete_project(app: AppHandle, id: String) -> Result<(), String> {
    let dir = session_dir(&app, &id)?;
    std::fs::remove_dir_all(&dir).map_err(|e| format!("the project could not be deleted: {e}"))
}

/// Make a project out of a video or picture. Returns its ID.
#[tauri::command]
pub async fn import_project(app: AppHandle, state: State<'_, EditorState>, path: String) -> Result<String, String> {
    let dir = paths::new_project_dir(&app).map_err(|e| e.to_string())?;
    let cancel = task(&state);
    blocking(move || {
        let progress = report(&app, "import", "work");
        if let Err(error) = crate::import::import(&dir, Path::new(&path), &cancel, progress) {
            std::fs::remove_dir_all(&dir).ok();
            return Err(error);
        }
        Ok(dir.file_name().unwrap_or_default().to_string_lossy().into_owned())
    })
    .await
}

#[tauri::command]
pub async fn open_projects_window(app: AppHandle) -> Result<(), String> {
    if let Some(existing) = app.get_webview_window(PROJECTS_LABEL) {
        let _ = existing.set_focus();
        return Ok(());
    }
    let page = WebviewUrl::App("index.html?projects=1".into());
    let builder = WebviewWindowBuilder::new(&app, PROJECTS_LABEL, page)
        .title("Revate — Projects")
        .inner_size(960.0, 660.0)
        .min_inner_size(640.0, 420.0)
        .center();
    chrome(builder).build().map(|_| ()).map_err(|e| e.to_string())
}
