//! One running FFmpeg capture: started, timed, and always stopped.
//!
//! # Timing
//!
//! A capture does not begin when the process is spawned: opening the device
//! takes anywhere from 50 ms to over a second. The cursor trail and the audio
//! need the *real* start or the drawn pointer lags the video. FFmpeg's progress
//! stream says how much media it has written; subtracting that from "now" gives
//! the start plus some latency, and the smallest value ever seen has the least
//! latency in it. That estimate is good to about one frame on every platform.
//!
//! # Stopping
//!
//! `q` on stdin is FFmpeg's graceful quit. On Unix SIGINT is sent as well, since
//! a busy AVFoundation run loop can leave stdin unread. The wait is bounded, so
//! a wedged process can never leave the app stuck on "Finishing".

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};

use crate::utils::clock::SharedClock;

const STOP_GRACE: Duration = Duration::from_secs(10);

#[derive(Default)]
struct Observed {
    /// Estimated clock time of the first frame, in ms.
    start_ms: Option<f64>,
    stderr: String,
}

/// A live capture process.
pub struct CaptureProcess {
    child: Child,
    pub output: PathBuf,
    observed: Arc<Mutex<Observed>>,
}

/// A finished piece of media and when it began on the recording clock.
#[derive(Debug, Clone)]
pub struct Captured {
    pub path: PathBuf,
    pub start_ms: f64,
}

impl CaptureProcess {
    /// Start `cmd` writing `output`, and wait until it has produced media.
    ///
    /// `cmd` holds everything except the global flags and the output path.
    pub fn start(cmd: Command, output: &Path, clock: SharedClock, limit: Duration) -> Result<Self> {
        let mut capture = Self::spawn(cmd, output, clock)?;
        let deadline = Instant::now() + limit;
        loop {
            if capture.start_ms().is_some() {
                return Ok(capture);
            }
            if let Some(status) = capture.child.try_wait()? {
                // Let the stderr reader finish so the reason is complete.
                std::thread::sleep(Duration::from_millis(50));
                bail!("{}", capture.explain(status));
            }
            if Instant::now() >= deadline {
                capture.kill();
                bail!("no picture arrived within {} seconds", limit.as_secs());
            }
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    fn spawn(mut cmd: Command, output: &Path, clock: SharedClock) -> Result<Self> {
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent)?;
        }
        cmd.args(["-progress", "pipe:1", "-stats_period", "0.1", "-y"])
            .arg(output)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd.spawn().context("could not start FFmpeg")?;
        let observed = Arc::new(Mutex::new(Observed::default()));

        let stdout = child.stdout.take().context("FFmpeg has no stdout")?;
        let seen = observed.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Some(micros) = line
                    .strip_prefix("out_time_us=")
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .filter(|v| *v > 0.0)
                else {
                    continue;
                };
                let estimate = clock.now_ms() - micros / 1000.0;
                let mut seen = seen.lock().unwrap();
                seen.start_ms = Some(seen.start_ms.map_or(estimate, |s| s.min(estimate)));
            }
        });

        let stderr = child.stderr.take().context("FFmpeg has no stderr")?;
        let seen = observed.clone();
        std::thread::spawn(move || {
            // Drained for as long as the process lives: an unread pipe fills up
            // and would freeze the recording.
            let mut reader = BufReader::new(stderr);
            let mut chunk = [0u8; 4096];
            while let Ok(n) = reader.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut seen = seen.lock().unwrap();
                if seen.stderr.len() < 16_384 {
                    seen.stderr.push_str(&String::from_utf8_lossy(&chunk[..n]));
                }
            }
        });

        Ok(Self { child, output: output.to_path_buf(), observed })
    }

    fn start_ms(&self) -> Option<f64> {
        self.observed.lock().unwrap().start_ms
    }

    /// True while the capture is still running.
    pub fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Finish the file and return it.
    pub fn stop(mut self) -> Result<Captured> {
        let died_early = !self.is_alive();
        if !died_early {
            self.request_stop();
        }
        let deadline = Instant::now() + STOP_GRACE;
        while self.is_alive() {
            if Instant::now() >= deadline {
                eprintln!("[capture] FFmpeg ignored the stop request, killing it");
                self.kill();
            } else {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
        let start_ms = self
            .start_ms()
            .ok_or_else(|| anyhow!("the capture never produced a frame"))?;
        let written = self.output.metadata().map(|m| m.len()).unwrap_or(0);
        if written == 0 {
            bail!("the capture produced an empty file");
        }
        if died_early {
            // Matroska needs no trailer, so what was recorded is still good.
            eprintln!("[capture] the capture had already ended; keeping what was recorded");
        }
        Ok(Captured { path: self.output.clone(), start_ms })
    }

    fn request_stop(&mut self) {
        if let Some(mut stdin) = self.child.stdin.take() {
            let _ = stdin.write_all(b"q");
            let _ = stdin.flush();
        }
        #[cfg(unix)]
        unsafe {
            libc::kill(self.child.id() as libc::pid_t, libc::SIGINT);
        }
    }

    fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn explain(&self, status: ExitStatus) -> String {
        let seen = self.observed.lock().unwrap();
        match seen.stderr.trim() {
            "" => format!("FFmpeg stopped ({status})"),
            text => text.lines().rev().take(3).collect::<Vec<_>>().join(" · "),
        }
    }
}

impl Drop for CaptureProcess {
    fn drop(&mut self) {
        // Never leave a process holding the screen or the camera.
        if self.is_alive() {
            self.request_stop();
            std::thread::sleep(Duration::from_millis(200));
            if self.is_alive() {
                self.kill();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::clock::Clock;
    use crate::utils::{ffmpeg, ffprobe};

    fn source() -> Command {
        let mut cmd = ffmpeg::ffmpeg();
        cmd.args(["-hide_banner", "-loglevel", "error", "-re", "-f", "lavfi", "-i"])
            .args(["testsrc=size=320x240:rate=30", "-c:v", "libx264"])
            .args(["-preset", "ultrafast", "-tune", "zerolatency"]);
        cmd
    }

    #[test]
    fn a_capture_stops_quickly_and_leaves_a_playable_file() {
        let dir = std::env::temp_dir().join(format!("revate-proc-{}", std::process::id()));
        let clock = Arc::new(Clock::start());
        let capture =
            CaptureProcess::start(source(), &dir.join("a.mkv"), clock.clone(), Duration::from_secs(10))
                .unwrap();
        std::thread::sleep(Duration::from_millis(700));
        let asked = Instant::now();
        let done = capture.stop().unwrap();
        assert!(asked.elapsed() < Duration::from_secs(5));
        // `-re` delivers its first half second at once, so "start" can predate the clock.
        assert!(done.start_ms > -1000.0 && done.start_ms < clock.now_ms());
        assert!(ffprobe::probe(&done.path).unwrap().duration_ms > 300);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn a_capture_that_cannot_start_says_why() {
        let mut cmd = ffmpeg::ffmpeg();
        cmd.args(["-hide_banner", "-loglevel", "error", "-i", "/no/such/device"]);
        let out = std::env::temp_dir().join("revate-never.mkv");
        let error = CaptureProcess::start(cmd, &out, Arc::new(Clock::start()), Duration::from_secs(5))
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("No such file"), "{error}");
    }
}
