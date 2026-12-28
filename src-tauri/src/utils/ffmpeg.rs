//! Finding and launching the FFmpeg tools.
//!
//! Release builds ship `ffmpeg` and `ffprobe` next to the app binary (Tauri
//! "sidecars"), so a user never has to install anything. Development builds
//! usually have no sidecar and fall back to whatever is on `PATH`.
//! `REVATE_FFMPEG_DIR` overrides both, which is handy for trying a version.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// A ready-to-configure `ffmpeg` invocation.
pub fn ffmpeg() -> Command {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    tool(PATH.get_or_init(|| locate("ffmpeg")))
}

/// A ready-to-configure `ffprobe` invocation.
pub fn ffprobe() -> Command {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    tool(PATH.get_or_init(|| locate("ffprobe")))
}

/// True when the tools can actually be started.
pub fn available() -> bool {
    let runs = |mut cmd: Command| {
        cmd.arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    };
    runs(ffmpeg()) && runs(ffprobe())
}

/// True when this FFmpeg build has the named encoder *and* can open it here.
/// Hardware encoders are routinely compiled in on machines without the hardware.
pub fn encoder_works(name: &str) -> bool {
    ffmpeg()
        .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i"])
        .args(["color=black:s=256x256:d=0.1", "-pix_fmt", "yuv420p", "-c:v", name])
        .args(["-f", "null", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn locate(name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let candidates = [
        std::env::var_os("REVATE_FFMPEG_DIR").map(PathBuf::from),
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(PathBuf::from)),
    ];
    candidates
        .into_iter()
        .flatten()
        .map(|dir| dir.join(&file))
        .find(|path| path.is_file())
        .unwrap_or_else(|| PathBuf::from(name))
}

#[cfg_attr(not(windows), allow(unused_mut))]
fn tool(path: &PathBuf) -> Command {
    let mut cmd = Command::new(path);
    #[cfg(windows)]
    {
        // Otherwise every probe flashes a console window over the app.
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}
