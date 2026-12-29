// Shapes shared with the Rust side (`edit.rs` and `commands/`).

export interface Rect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface DisplayRect extends Rect {
  index: number;
  name: string;
  scaleFactor: number;
  isPrimary: boolean;
}

export interface Device {
  id: string;
  name: string;
}

export interface WindowInfo {
  id: number;
  title: string;
  app: string;
  rect: Rect;
}

export interface SystemCheck {
  platform: string;
  ffmpeg: boolean;
  wayland: boolean;
  /** False when this Wayland desktop hides clicks from us. */
  clicks: boolean;
}

export interface RecordOptions {
  displayIndex: number;
  area: Rect | null;
  windowId: number | null;
  /** Ask for a window rather than a screen, on Wayland. */
  window: boolean;
  mic: string | null;
  systemAudio: string | null;
  camera: string | null;
  fps: number;
}

export type Action = "record" | "picture" | "pause" | "mark" | "draw";

export interface Settings {
  keepRunning: boolean;
  /** Such as `Control+Shift+Digit2`; empty for none. */
  shortcuts: Record<Action, string>;
}

export interface SettingsPage {
  settings: Settings;
  /** Shortcuts another app holds. */
  taken: Action[];
  shortcutsWork: boolean;
  tray: boolean;
}

export interface RecordingStatus {
  phase: "idle" | "starting" | "recording" | "paused" | "finishing";
  elapsedMs: number;
  micLevel: number;
  drawing: boolean;
  failed: boolean;
}

export interface Clip {
  start: number;
  end: number;
  speed: number;
  muted: boolean;
  /** How the video gets here from the clip before. */
  transition: string;
}

export interface Zoom {
  start: number;
  end: number;
  level: number;
  follow: boolean;
  x: number;
  y: number;
  instant: boolean;
  /** How far the pointer may stray from the middle before the view follows. */
  calm: number;
}

/** A stretch with another arrangement of recording and webcam. */
export interface Scene {
  start: number;
  end: number;
  layout: string;
  turn: number;
  tilt: number;
}

/** Colour correction; everything is 0 when untouched. */
export interface Grade {
  exposure: number;
  contrast: number;
  saturation: number;
  warmth: number;
  fade: number;
}

export interface Cue {
  start: number;
  end: number;
  text: string;
}

export type OverlayKind =
  | "text"
  | "arrow"
  | "box"
  | "spotlight"
  | "blur"
  | "pixelate"
  | "hide"
  | "image";

export interface Overlay extends Rect {
  kind: OverlayKind;
  start: number;
  end: number;
  text: string;
  color: string;
  style: string;
  animation: string;
  file: string | null;
  source: string;
}

/** Words spoken by a computer voice. */
export interface Line {
  start: number;
  text: string;
  voice: string;
  speed: number;
  /** Language of the text, such as "en". */
  language: string;
  /** The spoken sound; missing until it has been made. */
  file: string | null;
  length: number;
}

export interface Edit {
  version: number;
  name: string;
  clips: Clip[];
  zoom: {
    enabled: boolean;
    auto: boolean;
    smart: boolean;
    strength: number;
    speed: number;
    motionBlur: number;
    items: Zoom[];
  };
  cursor: {
    visible: boolean;
    style: string;
    color: string;
    size: number;
    smoothing: number;
    shapes: boolean;
    hideIdle: boolean;
    motionBlur: number;
    press: boolean;
    clickEffect: string;
    spotlight: boolean;
    clickSound: boolean;
    keySound: boolean;
    sound: string;
    soundVolume: number;
  };
  frame: {
    aspect: string;
    fill: boolean;
    crop: [number, number, number, number] | null;
    background: string;
    color: string;
    gradient: string;
    image: string | null;
    blur: number;
    padding: number;
    radius: number;
    shadow: number;
    border: number;
    borderColor: string;
    window: string;
    lightWindow: boolean;
    title: string;
    grade: Grade;
  };
  camera: {
    visible: boolean;
    background: string;
    shape: string;
    x: number;
    y: number;
    size: number;
    mirror: boolean;
    shrinkOnZoom: boolean;
    shadow: number;
    border: number;
    borderColor: string;
    grade: Grade;
  };
  audio: {
    mic: number;
    system: number;
    enhanceVoice: boolean;
    muted: boolean;
    music: string | null;
    musicVolume: number;
    duck: boolean;
    voiceover: number;
  };
  captions: {
    visible: boolean;
    style: string;
    size: number;
    color: string;
    y: number;
    cues: Cue[];
  };
  showKeys: boolean;
  overlays: Overlay[];
  scenes: Scene[];
  voiceover: Line[];
}

export interface ProjectData {
  id: string;
  name: string;
  width: number;
  height: number;
  duration: number;
  hasMic: boolean;
  hasSystem: boolean;
  hasCamera: boolean;
  hasSound: boolean;
  hasPointer: boolean;
  clicks: number[];
  markers: number[];
  edit: Edit;
  defaultFolder: string;
  notices: string[];
}

export interface EditResult {
  edit: Edit;
  duration: number;
  width: number;
  height: number;
  zooms: Zoom[];
}

export interface ExportSettings {
  format: "mp4" | "gif" | "webm" | "mov";
  resolution: number | null;
  fps: number;
  quality: "small" | "balanced" | "best";
}

export interface ProjectInfo {
  id: string;
  name: string;
  sizeBytes: number;
  durationMs: number;
  width: number;
  height: number;
  thumbPath: string | null;
  modifiedMs: number;
}
