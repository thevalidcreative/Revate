//! One picture of the screen.

use std::path::Path;
use std::process::Stdio;

use anyhow::{bail, Result};

use crate::capture::platform::{candidates, ScreenSource};
use crate::utils::ffmpeg::ffmpeg;

/// Save the screen as it is now.
pub fn take(source: &ScreenSource, output: &Path) -> Result<()> {
    let mut reason = String::new();
    for input in candidates(source)? {
        let mut cmd = ffmpeg();
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"]);
        input.attach(&mut cmd);
        if let Some(filter) = &input.filter {
            cmd.args(["-vf", filter]);
        }
        let out = cmd.args(["-frames:v", "1", "-update", "1"]).arg(output).stdin(Stdio::null()).output()?;
        if out.status.success() && output.metadata().is_ok_and(|m| m.len() > 0) {
            return Ok(());
        }
        reason = String::from_utf8_lossy(&out.stderr).trim().to_string();
    }
    bail!("the screen could not be photographed: {reason}")
}
