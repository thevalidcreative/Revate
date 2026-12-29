//! What the app remembers while it runs.

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use crate::capture::session::Take;
use crate::input::tracker::Tracker;

/// A take in progress.
pub struct ActiveTake {
    pub id: String,
    pub dir: PathBuf,
    pub take: Take,
    pub tracker: Option<Tracker>,
    /// Recorded time before the current stretch, in ms.
    pub banked_ms: f64,
    /// When the current stretch began; `None` while paused.
    pub since: Option<Instant>,
    /// The recorded part of the desktop, in physical pixels.
    pub area: crate::utils::capture_meta::PixelRect,
    /// A whole screen shared on Wayland, which shows our own windows too.
    pub whole_screen: bool,
    pub notices: Vec<String>,
}

impl ActiveTake {
    pub fn elapsed_ms(&self) -> f64 {
        self.banked_ms + self.since.map_or(0.0, |s| s.elapsed().as_secs_f64() * 1000.0)
    }
}

#[derive(Default)]
pub enum Phase {
    #[default]
    Idle,
    Starting,
    Recording(Box<ActiveTake>),
    /// Files are being closed and joined.
    Finishing,
}

#[derive(Default)]
pub struct RecordingState {
    pub phase: Mutex<Phase>,
    /// What the recorder window is set to, for starting without it. The inner
    /// `None` means something still has to be chosen there.
    pub choice: Mutex<Option<Option<crate::commands::recording::RecordOptions>>>,
    /// Windows put away for the recording.
    pub hidden: Mutex<Vec<String>>,
    /// Something to tell the user in the next window that opens.
    pub notice: Mutex<Option<String>>,
    /// The screen or window chosen for the next recording, on Wayland.
    pub cast: Mutex<Option<std::sync::Arc<crate::capture::platform::Cast>>>,
    /// Labels of the per-monitor overlay windows, in display order.
    pub picker_windows: Mutex<Vec<String>>,
    /// Index (into `available_monitors`) of the display the user picked.
    pub selected_display: Mutex<Option<usize>>,
}
