//! The edit document: every choice made in the editor, saved as `edit.json`.
//!
//! The recording itself is never changed. The preview and the export both
//! render from this document with the same code, so they cannot disagree. All
//! times are seconds in the *source* recording and all positions are fractions
//! (0–1) of the recorded frame, so an edit survives cuts, crops and any output
//! size. Every field has a default, so old files keep loading.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const EDIT_FILE: &str = "edit.json";

macro_rules! document {
    ($(#[$meta:meta])* $name:ident { $($(#[$fmeta:meta])* $field:ident : $ty:ty = $default:expr),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", default)]
        pub struct $name { $($(#[$fmeta])* pub $field: $ty),* }
        impl Default for $name {
            fn default() -> Self { Self { $($field: $default),* } }
        }
    };
}

/// How far the pointer may stray before a zoom follows it.
pub const CALM: f64 = 0.24;

document! {
    /// A stretch of the recording that stays in the video, at some speed.
    /// Whatever no clip covers is cut out.
    Clip {
        start: f64 = 0.0,
        end: f64 = 0.0,
        speed: f64 = 1.0,
        muted: bool = false,
        /// How the video gets here from the clip before: `cut`, `fade`,
        /// `black`, `white`, `push`, `wipe` or `zoom`.
        transition: String = "cut".into(),
    }
}

document! {
    Zoom {
        start: f64 = 0.0,
        end: f64 = 0.0,
        level: f64 = 1.8,
        /// Keep the pointer in view instead of holding on `x`, `y`.
        follow: bool = true,
        x: f64 = 0.5,
        y: f64 = 0.5,
        /// Jump there instead of gliding.
        instant: bool = false,
        /// How far from the middle the pointer may go before the view follows,
        /// as a fraction of the view.
        calm: f64 = CALM,
    }
}

document! {
    /// A stretch with another arrangement of recording and webcam, seen from
    /// another angle.
    Scene {
        start: f64 = 0.0,
        end: f64 = 0.0,
        /// `normal`, `camera` (webcam fills the video), `split` (side by side)
        /// or `screen` (no webcam).
        layout: String = "normal".into(),
        /// Turn of the recording in space, -1 to 1.
        turn: f64 = 0.0,
        tilt: f64 = 0.0,
    }
}

document! {
    /// Colour correction. Everything is 0 when untouched.
    Grade {
        exposure: f64 = 0.0,
        contrast: f64 = 0.0,
        saturation: f64 = 0.0,
        warmth: f64 = 0.0,
        fade: f64 = 0.0,
    }
}

document! {
    ZoomSettings {
        enabled: bool = true,
        /// Plan zooms from the clicks. Off once zooms are edited by hand.
        auto: bool = true,
        /// Frame the whole button, field or panel that was clicked.
        smart: bool = true,
        /// Multiplies how far automatic zooms go in.
        strength: f64 = 1.0,
        /// 0 is slow and calm, 1 is quick.
        speed: f64 = 0.45,
        motion_blur: f64 = 0.35,
        items: Vec<Zoom> = Vec::new(),
    }
}

document! {
    Cursor {
        visible: bool = true,
        /// `mac`, `light`, `accent`, `outline` or `dot`.
        style: String = "mac".into(),
        color: String = "#7c5cff".into(),
        size: f64 = 1.5,
        /// 0 follows the hand exactly, 1 is very smooth.
        smoothing: f64 = 0.5,
        /// Change into a hand or text cursor like the real one did.
        shapes: bool = true,
        hide_idle: bool = true,
        motion_blur: f64 = 0.4,
        /// Shrink a little while the button is down.
        press: bool = true,
        /// `ring`, `pulse`, `burst` or `none`.
        click_effect: String = "ring".into(),
        /// Dim everything except a circle around the pointer.
        spotlight: bool = false,
        click_sound: bool = false,
        key_sound: bool = false,
        /// `click`, `soft` or `pop`.
        sound: String = "click".into(),
        sound_volume: f64 = 0.5,
    }
}

document! {
    Frame {
        /// `source`, `16:9`, `9:16`, `1:1`, `4:5`, `4:3` or `21:9`.
        aspect: String = "source".into(),
        /// Fill the canvas and follow the action instead of showing everything.
        fill: bool = false,
        /// Part of the recording to keep: x, y, width, height.
        crop: Option<[f64; 4]> = None,
        /// `none`, `color`, `gradient` or `image`.
        background: String = "gradient".into(),
        color: String = "#1b1b25".into(),
        gradient: String = "aurora".into(),
        /// File name of an imported picture inside the project folder.
        image: Option<String> = None,
        blur: f64 = 0.0,
        /// Space around the recording, as a fraction of the shorter side.
        padding: f64 = 0.07,
        radius: f64 = 0.018,
        shadow: f64 = 0.6,
        /// Outline around the recording, 0 for none.
        border: f64 = 0.0,
        border_color: String = "#ffffff".into(),
        /// A window drawn around it: `none`, `mac`, `windows` or `browser`.
        window: String = "none".into(),
        light_window: bool = false,
        /// Window title, or the address in a browser.
        title: String = String::new(),
        grade: Grade = Grade::default(),
    }
}

document! {
    Camera {
        visible: bool = true,
        /// What to do with the room behind the person: `none`, `blur` or `remove`.
        background: String = "none".into(),
        /// `circle`, `rounded` or `square`.
        shape: String = "circle".into(),
        /// Centre of the bubble on the canvas.
        x: f64 = 0.88,
        y: f64 = 0.84,
        size: f64 = 0.24,
        mirror: bool = true,
        /// Make room while zoomed in.
        shrink_on_zoom: bool = true,
        shadow: f64 = 0.6,
        border: f64 = 0.0,
        border_color: String = "#ffffff".into(),
        grade: Grade = Grade::default(),
    }
}

document! {
    Audio {
        mic: f64 = 1.0,
        system: f64 = 0.8,
        /// Reduce background noise and even out the voice.
        enhance_voice: bool = true,
        muted: bool = false,
        /// File name of imported music inside the project folder.
        music: Option<String> = None,
        music_volume: f64 = 0.25,
        /// Turn the music down while someone speaks.
        duck: bool = true,
        /// Loudness of voiceover lines.
        voiceover: f64 = 1.0,
    }
}

document! {
    /// Words spoken by a computer voice.
    Line {
        /// When it starts. It then plays at its own pace, whatever the speed of
        /// the video.
        start: f64 = 0.0,
        text: String = String::new(),
        voice: String = "heart".into(),
        speed: f64 = 1.0,
        /// Language of the text, such as `en`.
        language: String = "en".into(),
        /// The spoken sound inside the project folder, once there is one.
        file: Option<String> = None,
        /// How long that takes, in seconds.
        length: f64 = 0.0,
    }
}

document! {
    Cue { start: f64 = 0.0, end: f64 = 0.0, text: String = String::new() }
}

document! {
    Captions {
        visible: bool = true,
        /// `box`, `outline` or `highlight`.
        style: String = "box".into(),
        size: f64 = 1.0,
        color: String = "#ffffff".into(),
        /// Vertical position on the canvas.
        y: f64 = 0.9,
        cues: Vec<Cue> = Vec::new(),
    }
}

document! {
    /// Something drawn over the recording for a while.
    Overlay {
        /// `text`, `arrow`, `box`, `blur`, `pixelate`, `hide`,
        /// `spotlight` or `image`.
        kind: String = "text".into(),
        start: f64 = 0.0,
        end: f64 = 0.0,
        x: f64 = 0.4,
        y: f64 = 0.4,
        width: f64 = 0.2,
        height: f64 = 0.1,
        text: String = String::new(),
        color: String = "#ffffff".into(),
        /// Of text: `box`, `outline` or `plain`.
        style: String = "box".into(),
        /// How it appears: `fade`, `pop`, `slide` or `type`.
        animation: String = "fade".into(),
        /// File name of an imported picture inside the project folder.
        file: Option<String> = None,
        /// Where it came from; `secret` for the automatic privacy scan.
        source: String = String::new(),
    }
}

document! {
    Edit {
        version: u32 = 1,
        name: String = String::new(),
        clips: Vec<Clip> = Vec::new(),
        zoom: ZoomSettings = ZoomSettings::default(),
        cursor: Cursor = Cursor::default(),
        frame: Frame = Frame::default(),
        camera: Camera = Camera::default(),
        audio: Audio = Audio::default(),
        captions: Captions = Captions::default(),
        show_keys: bool = true,
        overlays: Vec<Overlay> = Vec::new(),
        scenes: Vec<Scene> = Vec::new(),
        voiceover: Vec<Line> = Vec::new(),
    }
}

/// Clean one number: anything not finite becomes `low`.
fn fix(value: &mut f64, low: f64, high: f64) {
    *value = if value.is_finite() { value.clamp(low, high) } else { low };
}

/// The file inside a project that an edit names. Only the last part counts, so
/// an edit can never point outside its own folder.
pub fn project_file(dir: &Path, name: &str) -> Option<PathBuf> {
    Some(dir.join(Path::new(name).file_name()?))
}

impl Grade {
    fn sanitize(&mut self) {
        for value in [&mut self.exposure, &mut self.contrast, &mut self.saturation, &mut self.warmth] {
            *value = if value.is_finite() { value.clamp(-1.0, 1.0) } else { 0.0 };
        }
        fix(&mut self.fade, 0.0, 1.0);
    }
}

impl Edit {
    /// Whether the webcam is ever seen.
    pub fn uses_camera(&self) -> bool {
        self.camera.visible || self.scenes.iter().any(|s| matches!(s.layout.as_str(), "camera" | "split"))
    }

    /// Read a project's edit, or start a fresh one.
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join(EDIT_FILE))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// Save through a temporary file, so a crash can never leave half an edit.
    pub fn save(&self, dir: &Path) -> Result<()> {
        let temp = dir.join(".edit.json.new");
        std::fs::write(&temp, serde_json::to_vec_pretty(self)?).context("could not save the edit")?;
        std::fs::rename(&temp, dir.join(EDIT_FILE)).context("could not save the edit")
    }

    /// Force every value into a range the renderer can handle.
    pub fn sanitized(mut self, duration: f64) -> Self {
        for clip in &mut self.clips {
            fix(&mut clip.start, 0.0, duration);
            fix(&mut clip.end, 0.0, duration);
            fix(&mut clip.speed, 0.25, 16.0);
        }
        self.clips.retain(|c| c.end - c.start >= 0.03);
        self.clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        for i in 1..self.clips.len() {
            let previous = self.clips[i - 1].end;
            self.clips[i].start = self.clips[i].start.max(previous);
        }
        self.clips.retain(|c| c.end - c.start >= 0.03);
        if self.clips.is_empty() {
            self.clips.push(Clip { end: duration, ..Clip::default() });
        }

        fix(&mut self.zoom.strength, 0.2, 2.0);
        fix(&mut self.zoom.speed, 0.0, 1.0);
        fix(&mut self.zoom.motion_blur, 0.0, 1.0);
        for zoom in &mut self.zoom.items {
            fix(&mut zoom.start, 0.0, duration);
            fix(&mut zoom.end, 0.0, duration);
            fix(&mut zoom.level, 1.0, 5.0);
            fix(&mut zoom.calm, 0.0, 0.5);
            fix(&mut zoom.x, 0.0, 1.0);
            fix(&mut zoom.y, 0.0, 1.0);
        }
        self.zoom.items.retain(|z| z.end > z.start);
        self.zoom.items.sort_by(|a, b| a.start.total_cmp(&b.start));

        fix(&mut self.cursor.size, 0.5, 5.0);
        fix(&mut self.cursor.smoothing, 0.0, 1.0);
        fix(&mut self.cursor.motion_blur, 0.0, 1.0);
        fix(&mut self.cursor.sound_volume, 0.0, 1.0);

        let frame = &mut self.frame;
        fix(&mut frame.padding, 0.0, 0.3);
        fix(&mut frame.radius, 0.0, 0.2);
        fix(&mut frame.shadow, 0.0, 1.0);
        fix(&mut frame.blur, 0.0, 1.0);
        fix(&mut frame.border, 0.0, 1.0);
        frame.grade.sanitize();
        if let Some([x, y, w, h]) = &mut frame.crop {
            fix(x, 0.0, 0.95);
            fix(y, 0.0, 0.95);
            fix(w, 0.05, 1.0 - *x);
            fix(h, 0.05, 1.0 - *y);
        }

        fix(&mut self.camera.x, 0.0, 1.0);
        fix(&mut self.camera.y, 0.0, 1.0);
        fix(&mut self.camera.size, 0.05, 1.0);
        fix(&mut self.camera.shadow, 0.0, 1.0);
        fix(&mut self.camera.border, 0.0, 1.0);
        self.camera.grade.sanitize();
        for scene in &mut self.scenes {
            fix(&mut scene.start, 0.0, duration);
            fix(&mut scene.end, 0.0, duration);
            for value in [&mut scene.turn, &mut scene.tilt] {
                *value = if value.is_finite() { value.clamp(-1.0, 1.0) } else { 0.0 };
            }
        }
        self.scenes.retain(|s| s.end > s.start);
        self.scenes.sort_by(|a, b| a.start.total_cmp(&b.start));
        fix(&mut self.audio.music_volume, 0.0, 2.0);
        fix(&mut self.audio.mic, 0.0, 3.0);
        fix(&mut self.audio.system, 0.0, 3.0);
        fix(&mut self.audio.voiceover, 0.0, 2.0);
        for line in &mut self.voiceover {
            fix(&mut line.start, 0.0, duration);
            fix(&mut line.speed, 0.5, 2.0);
            fix(&mut line.length, 0.0, 3600.0);
        }
        fix(&mut self.captions.size, 0.4, 3.0);
        fix(&mut self.captions.y, 0.05, 0.97);
        for overlay in &mut self.overlays {
            fix(&mut overlay.start, 0.0, duration);
            fix(&mut overlay.end, 0.0, duration);
            // Arrows may point left or up, so width and height can be negative.
            fix(&mut overlay.x, -1.0, 2.0);
            fix(&mut overlay.y, -1.0, 2.0);
            fix(&mut overlay.width, -2.0, 2.0);
            fix(&mut overlay.height, -2.0, 2.0);
        }
        self
    }
}

/// `#rrggbb` to RGB; white when it does not parse.
pub fn parse_color(text: &str) -> [u8; 3] {
    let hex = text.trim_start_matches('#');
    let part = |i: usize| hex.get(i..i + 2).and_then(|h| u8::from_str_radix(h, 16).ok());
    match (hex.len(), part(0), part(2), part(4)) {
        (6, Some(r), Some(g), Some(b)) => [r, g, b],
        _ => [255, 255, 255],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_take_their_defaults() {
        let edit: Edit = serde_json::from_str(r#"{"cursor":{"size":2.0}}"#).unwrap();
        assert_eq!(edit.cursor.size, 2.0);
        assert_eq!(edit.cursor.style, "mac");
        assert_eq!(edit.frame, Frame::default());
    }

    #[test]
    fn overlapping_clips_never_repeat_footage() {
        let clip = |start, end| Clip { start, end, ..Clip::default() };
        let edit = Edit { clips: vec![clip(4.0, 9.0), clip(0.0, 5.0), clip(4.0, 4.5)], ..Edit::default() };
        let clips = edit.sanitized(8.0).clips;
        assert_eq!(clips, vec![clip(0.0, 5.0), clip(5.0, 8.0)]);
    }

    #[test]
    fn nonsense_numbers_are_contained() {
        let mut edit = Edit::default();
        edit.cursor.size = f64::NAN;
        edit.frame.crop = Some([0.9, 0.5, 5.0, 5.0]);
        let edit = edit.sanitized(1.0);
        assert_eq!(edit.cursor.size, 0.5);
        let [x, _, w, _] = edit.frame.crop.unwrap();
        assert!(x + w <= 1.0);
    }
}
