//! Screen and camera capture.
//!
//! [`platform`] knows how each operating system is asked for pixels, and is the
//! only file with per-OS capture arguments. [`process`] runs one FFmpeg capture
//! and stops it safely. [`session`] combines them into a take that can pause.

pub mod camera;
#[cfg(target_os = "linux")]
mod cursors;
pub mod platform;
#[cfg(target_os = "linux")]
pub mod portal;
pub mod process;
pub mod session;
pub mod still;
#[cfg(target_os = "linux")]
pub mod wayland;
pub mod windows;
