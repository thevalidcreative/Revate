//! How each platform is asked for screen pixels.
//!
//! * macOS: AVFoundation, addressed by screen ordinal.
//! * Windows: Desktop Duplication (`ddagrab`, GPU, up to the display's rate) when
//!   there is one display, else GDI, which addresses the whole virtual desktop
//!   and so cannot pick the wrong monitor.
//! * Linux: X11 (`x11grab`), or pictures from the desktop itself on Wayland
//!   (see [`super::wayland`]).
//!
//! [`candidates`] returns inputs in order of preference; the caller moves on to
//! the next one when a capture dies during start-up.

use std::sync::Arc;

use anyhow::{bail, Result};

use crate::utils::capture_meta::PixelRect;

#[cfg(target_os = "linux")]
pub use super::wayland::Cast;
/// Only Linux needs a desktop to share its screen.
#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub enum Cast {}

/// What to record.
#[derive(Debug, Clone)]
pub struct ScreenSource {
    pub display_index: usize,
    pub display_count: usize,
    pub display: PixelRect,
    /// The recorded rectangle, in the same global physical pixels as `display`.
    pub area: PixelRect,
    pub fps: u32,
    /// Let the OS draw the pointer into the frames.
    pub draw_cursor: bool,
    /// The screen or window being shared, on Wayland.
    pub cast: Option<Arc<Cast>>,
}

impl ScreenSource {
    fn is_full(&self) -> bool {
        self.area == self.display
    }

    /// `area` relative to the display's own corner.
    #[cfg_attr(target_os = "linux", allow(dead_code))]
    fn local(&self) -> (i32, i32) {
        (self.area.x - self.display.x, self.area.y - self.display.y)
    }
}

/// One way of capturing: FFmpeg input arguments plus the filter it needs.
#[derive(Debug, Clone)]
pub struct GrabInput {
    pub name: &'static str,
    pub args: Vec<String>,
    pub filter: Option<String>,
    /// Pictures for FFmpeg to read from file descriptor 3.
    #[cfg(unix)]
    pub pictures: Option<Arc<std::os::fd::OwnedFd>>,
}

impl GrabInput {
    fn new(name: &'static str, args: Vec<String>, filter: Option<String>) -> Self {
        Self {
            name,
            args,
            filter,
            #[cfg(unix)]
            pictures: None,
        }
    }

    /// Make a command read this input. Keep `self` until the command has started,
    /// and no longer, or the pictures never end.
    pub fn attach(&self, cmd: &mut std::process::Command) {
        #[cfg(target_os = "linux")]
        if let Some(pictures) = &self.pictures {
            use std::os::fd::AsRawFd;
            use std::os::unix::process::CommandExt;
            let from = pictures.as_raw_fd();
            // Only calls that are safe between fork and exec.
            unsafe {
                cmd.pre_exec(move || {
                    let done = if from == 3 { libc::fcntl(3, libc::F_SETFD, 0) } else { libc::dup2(from, 3) };
                    if done < 0 { Err(std::io::Error::last_os_error()) } else { Ok(()) }
                });
            }
        }
        cmd.args(&self.args);
    }
}

fn strings(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| s.to_string()).collect()
}

/// Clamp a rectangle into its display and force even sizes, which 4:2:0 needs.
pub fn normalize_area(area: PixelRect, display: PixelRect) -> Option<PixelRect> {
    let right = display.x + display.width as i32;
    let bottom = display.y + display.height as i32;
    let x = area.x.clamp(display.x, right);
    let y = area.y.clamp(display.y, bottom);
    let x2 = (area.x + area.width as i32).clamp(display.x, right);
    let y2 = (area.y + area.height as i32).clamp(display.y, bottom);
    let width = ((x2 - x).max(0) as u32) & !1;
    let height = ((y2 - y).max(0) as u32) & !1;
    (width >= 16 && height >= 16).then(|| PixelRect::new(x, y, width, height))
}

#[cfg(target_os = "macos")]
pub fn candidates(source: &ScreenSource) -> Result<Vec<GrabInput>> {
    let index = avfoundation_screen(source.display_index)?;
    let mut args = strings(&["-f", "avfoundation", "-capture_cursor"]);
    args.push(if source.draw_cursor { "1" } else { "0" }.into());
    args.extend(strings(&["-pixel_format", "nv12", "-framerate"]));
    args.push(source.fps.to_string());
    args.push("-i".into());
    args.push(format!("{index}:none"));
    let filter = (!source.is_full()).then(|| {
        let (x, y) = source.local();
        format!("crop={}:{}:{x}:{y}", source.area.width, source.area.height)
    });
    Ok(vec![GrabInput::new("avfoundation", args, filter)])
}

#[cfg(target_os = "windows")]
pub fn candidates(source: &ScreenSource) -> Result<Vec<GrabInput>> {
    let mut out = Vec::new();
    let cursor = if source.draw_cursor { "1" } else { "0" };
    // DXGI numbers outputs in its own order, so with several displays the index
    // could silently mean another monitor. GDI has no such ambiguity.
    if source.display_count == 1 {
        let (x, y) = source.local();
        let mut args = strings(&["-f", "lavfi", "-i"]);
        args.push(format!(
            "ddagrab=output_idx=0:framerate={}:draw_mouse={cursor}:offset_x={x}:offset_y={y}:video_size={}x{}",
            source.fps, source.area.width, source.area.height
        ));
        out.push(GrabInput::new("ddagrab", args, Some("hwdownload,format=bgra".into())));
    }
    let mut args = strings(&["-f", "gdigrab", "-draw_mouse", cursor, "-framerate"]);
    args.push(source.fps.to_string());
    args.extend(strings(&["-offset_x", &source.area.x.to_string()]));
    args.extend(strings(&["-offset_y", &source.area.y.to_string()]));
    args.push("-video_size".into());
    args.push(format!("{}x{}", source.area.width, source.area.height));
    args.extend(strings(&["-i", "desktop"]));
    out.push(GrabInput::new("gdigrab", args, None));
    let _ = source.is_full();
    Ok(out)
}

#[cfg(target_os = "linux")]
pub fn candidates(source: &ScreenSource) -> Result<Vec<GrabInput>> {
    if let Some(cast) = &source.cast {
        // Stamped on arrival, so a slow moment does not stretch the video.
        let mut args = strings(&["-use_wallclock_as_timestamps", "1", "-thread_queue_size", "4"]);
        args.extend(strings(&["-f", "rawvideo", "-pixel_format", cast.format(), "-framerate"]));
        args.push(source.fps.to_string());
        args.push("-video_size".into());
        args.push(format!("{}x{}", cast.width, cast.height));
        args.extend(strings(&["-i", "pipe:3"]));
        let mut input = GrabInput::new("pipewire", args, None);
        input.pictures = Some(Arc::new(cast.feed(source.fps)?));
        return Ok(vec![input]);
    }
    if is_wayland() {
        bail!("nothing was chosen to record");
    }
    let Some(display) = std::env::var("DISPLAY").ok().filter(|d| !d.is_empty()) else {
        bail!("no X11 display was found (DISPLAY is not set)");
    };
    let _ = source.is_full();
    let mut args = strings(&["-f", "x11grab", "-thread_queue_size", "64", "-draw_mouse"]);
    args.push(if source.draw_cursor { "1" } else { "0" }.into());
    args.push("-framerate".into());
    args.push(source.fps.to_string());
    args.push("-video_size".into());
    args.push(format!("{}x{}", source.area.width, source.area.height));
    args.push("-i".into());
    args.push(format!("{display}+{},{}", source.area.x, source.area.y));
    Ok(vec![GrabInput::new("x11grab", args, None)])
}

/// True in a Wayland session, where X11 capture only sees XWayland windows.
pub fn is_wayland() -> bool {
    cfg!(target_os = "linux")
        && (std::env::var("XDG_SESSION_TYPE").is_ok_and(|v| v.eq_ignore_ascii_case("wayland"))
            || std::env::var("WAYLAND_DISPLAY").is_ok_and(|v| !v.is_empty()))
}

/// Encoder arguments for live capture: fast enough to never drop frames, and
/// high quality, because the export re-encodes from this file.
pub fn capture_encoder(fps: u32) -> Vec<String> {
    let gop = fps.to_string();
    if cfg!(target_os = "macos") {
        strings(&[
            "-c:v", "h264_videotoolbox", "-b:v", "24M", "-realtime", "1", "-allow_sw", "1",
            "-g", &gop, "-pix_fmt", "yuv420p",
        ])
    } else {
        strings(&[
            "-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency", "-crf", "16",
            "-g", &gop, "-pix_fmt", "yuv420p",
        ])
    }
}

/// Colour conversion that is tagged the way players expect (BT.709, TV range).
pub const COLOR_FILTER: &str = "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p";
pub const COLOR_TAGS: [&str; 8] = [
    "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv",
];

/// Names FFmpeg prints for AVFoundation devices, as `(index, name)`.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn parse_avfoundation(stderr: &str, section: &str) -> Vec<(u32, String)> {
    let mut active = false;
    let mut out = Vec::new();
    for line in stderr.lines() {
        if line.contains("AVFoundation video devices") {
            active = section == "video";
            continue;
        }
        if line.contains("AVFoundation audio devices") {
            active = section == "audio";
            continue;
        }
        let Some((index, name)) = line
            .split_once("] [")
            .and_then(|(_, rest)| rest.split_once("] "))
        else {
            continue;
        };
        if let (true, Ok(index)) = (active, index.trim().parse()) {
            out.push((index, name.trim().to_string()));
        }
    }
    out
}

#[cfg(target_os = "macos")]
pub fn avfoundation_devices() -> Result<String> {
    use anyhow::Context;
    let out = crate::utils::ffmpeg::ffmpeg()
        .args(["-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""])
        .output()
        .context("could not start FFmpeg")?;
    Ok(String::from_utf8_lossy(&out.stderr).into_owned())
}

#[cfg(target_os = "macos")]
fn avfoundation_screen(ordinal: usize) -> Result<u32> {
    let devices = parse_avfoundation(&avfoundation_devices()?, "video");
    let wanted = format!("Capture screen {ordinal}");
    match devices.iter().find(|(_, name)| *name == wanted) {
        Some((index, _)) => Ok(*index),
        None => bail!(
            "macOS did not offer this screen. Allow Revate under System Settings → \
             Privacy & Security → Screen Recording, then restart Revate."
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_area_is_clamped_into_its_display_and_made_even() {
        let display = PixelRect::new(1920, 0, 1280, 720);
        let area = normalize_area(PixelRect::new(1900, -10, 401, 301), display).unwrap();
        assert_eq!(area, PixelRect::new(1920, 0, 380, 290));
    }

    #[test]
    fn an_area_off_the_display_is_refused() {
        let display = PixelRect::new(0, 0, 800, 600);
        assert!(normalize_area(PixelRect::new(900, 700, 100, 100), display).is_none());
    }

    #[test]
    fn avfoundation_lists_are_split_by_section() {
        let text = "[AVFoundation indev @ 0x1] AVFoundation video devices:\n\
            [AVFoundation indev @ 0x1] [0] FaceTime HD Camera\n\
            [AVFoundation indev @ 0x1] [1] Capture screen 0\n\
            [AVFoundation indev @ 0x1] AVFoundation audio devices:\n\
            [AVFoundation indev @ 0x1] [0] MacBook Microphone\n";
        assert_eq!(parse_avfoundation(text, "video").len(), 2);
        assert_eq!(parse_avfoundation(text, "audio"), vec![(0, "MacBook Microphone".into())]);
    }
}
