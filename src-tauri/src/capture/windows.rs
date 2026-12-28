//! Listing open windows, so one can be picked as the recording area.

use serde::Serialize;

use crate::utils::capture_meta::PixelRect;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInfo {
    pub id: u32,
    pub title: String,
    pub app: String,
    /// Global physical pixels, except on macOS where they are logical points.
    pub rect: PixelRect,
}

/// Visible windows, front to back, without Revate's own.
pub fn list() -> Vec<WindowInfo> {
    let own = std::process::id();
    let Ok(windows) = x_win::get_open_windows() else {
        return Vec::new();
    };
    windows
        .into_iter()
        .filter(|w| w.info.process_id != own)
        .filter(|w| w.position.width >= 80 && w.position.height >= 60)
        .map(|w| WindowInfo {
            id: w.id,
            title: w.title,
            app: w.info.name,
            rect: PixelRect::new(
                w.position.x,
                w.position.y,
                w.position.width.max(0) as u32,
                w.position.height.max(0) as u32,
            ),
        })
        .collect()
}

/// The focused window's app and title.
pub fn active() -> Option<(String, String)> {
    let window = x_win::get_active_window().ok()?;
    (window.info.process_id != std::process::id()).then_some((window.info.name, window.title))
}
