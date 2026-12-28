// Typed wrappers around the Rust commands registered in `src-tauri/src/lib.rs`.
import { useEffect, useRef } from "react";
import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

import type {
  Clip,
  Cue,
  Device,
  DisplayRect,
  Edit,
  EditResult,
  ExportSettings,
  Line,
  Overlay,
  ProjectData,
  ProjectInfo,
  RecordingStatus,
  RecordOptions,
  Rect,
  Settings,
  SettingsPage,
  SystemCheck,
  WindowInfo,
} from "@/types/app";

export const systemCheck = () => invoke<SystemCheck>("system_check");
export const listDisplays = () => invoke<DisplayRect[]>("list_display_rects");
export const selectedDisplay = () =>
  invoke<number | null>("get_selected_display");
export const openPicker = () => invoke<void>("open_display_picker");
export const closePickers = () => invoke<void>("close_all_pickers");
export const displayChosen = (index: number, area: Rect | null) =>
  invoke<void>("display_chosen", { index, area });

export const listMicrophones = () => invoke<Device[]>("list_audio_inputs");
export const listSystemAudio = () =>
  invoke<Device[]>("list_system_audio_devices");
export const listCameras = () => invoke<Device[]>("list_cameras");
export const listWindows = () => invoke<WindowInfo[]>("list_windows");

export const startRecording = (options: RecordOptions) =>
  invoke<void>("start_recording", { options });
/** On Wayland the desktop itself asks what to share. */
export const shareScreen = (window: boolean) =>
  invoke<void>("share_screen", { window });
export const stopSharing = () => invoke<void>("stop_sharing");
export const takePicture = (options: RecordOptions) =>
  invoke<void>("take_picture", { options });
/** For the tray and shortcuts; null when something still has to be chosen. */
export const rememberChoice = (options: RecordOptions | null) =>
  invoke<void>("remember_choice", { options });
export const takeNotice = () => invoke<string | null>("take_notice");
export const getSettings = () => invoke<SettingsPage>("get_settings");
export const saveSettings = (settings: Settings) =>
  invoke<SettingsPage>("save_settings", { settings });
/** Let the next keys reach the page instead of doing something. */
export const pauseShortcuts = (paused: boolean) =>
  invoke<void>("pause_shortcuts", { paused });
export const togglePrompter = () => invoke<void>("toggle_prompter");
export const recordingStatus = () =>
  invoke<RecordingStatus>("recording_status");
export const togglePause = () => invoke<void>("toggle_pause");
export const markMoment = () => invoke<void>("mark_moment");
export const canDraw = () => invoke<boolean>("can_draw");
export const toggleDrawing = () => invoke<void>("toggle_drawing");
export const stopRecording = () => invoke<void>("stop_recording");
export const cancelRecording = () => invoke<void>("cancel_recording");

export const openProject = (id: string, previewSize: number) =>
  invoke<ProjectData>("open_project", { id, previewSize });
/** True when automatic zooms may have changed. */
export const lookAtClicks = (id: string) =>
  invoke<boolean>("look_at_clicks", { id });
/** `save: false` only tries the edit out in the preview. */
export const setEdit = (id: string, edit: Edit, save = true) =>
  invoke<EditResult>("set_edit", { id, edit, save });
export const previewFrame = (id: string, time: number) =>
  invoke<ArrayBuffer>("preview_frame", { id, time });
export const previewSound = (id: string) =>
  invoke<string | null>("preview_sound", { id });
export const waveform = (id: string) => invoke<number[]>("waveform", { id });
export const suggestPace = (id: string) =>
  invoke<Clip[]>("suggest_pace", { id });
export const makeCaptions = (
  id: string,
  model: string,
  language: string | null,
  translate: boolean,
) => invoke<Cue[]>("make_captions", { id, model, language, translate });
export const findSecrets = (
  id: string,
  wanted: { keys: boolean; emails: boolean; cards: boolean },
) => invoke<Overlay[]>("find_secrets", { id, wanted });
/** Speak lines aloud into the project; gives a file and length for each. */
export const speak = (id: string, lines: Pick<Line, "text" | "voice" | "speed" | "language">[]) =>
  invoke<{ file: string; length: number }[]>("speak", { id, lines });
/** Make a copy in another language; gives its ID. Without a voice only text is translated. */
export const translateProject = (id: string, wish: { to: string; from: string | null; voice: string | null }) =>
  invoke<string>("translate_project", { id, wish });
/** The text on screen at a moment of the finished video. */
export const readText = (id: string, edit: Edit, time: number) =>
  invoke<string>("read_text", { id, edit, time });
export const cancelTask = () => invoke<void>("cancel_task");
/** Copy a file into the project; gives its name there. */
export const addFile = (
  id: string,
  path: string,
  kind: "background" | "picture" | "music",
) => invoke<string>("add_file", { id, path, kind });
export const listPresets = () => invoke<Record<string, Edit>>("list_presets");
export const savePreset = (name: string, edit: Edit | null) =>
  invoke<Record<string, Edit>>("save_preset", { name, edit });
export const openEditor = (id: string) => invoke<void>("open_editor", { id });
export const newRecording = () => invoke<void>("new_recording");

export const exportVideo = (
  id: string,
  edit: Edit,
  settings: ExportSettings,
  folder: string,
  name: string,
) =>
  invoke<{ path: string; bytes: number }>("export_video", {
    id,
    edit,
    settings,
    folder,
    name,
  });
export const cancelExport = () => invoke<void>("cancel_export");
export const savePicture = (
  id: string,
  edit: Edit,
  time: number,
  folder: string,
) => invoke<string>("save_picture", { id, edit, time, folder });
export const saveCaptions = (id: string, edit: Edit, folder: string) =>
  invoke<string>("save_captions", { id, edit, folder });
export const saveGuide = (id: string, edit: Edit, folder: string) =>
  invoke<string>("save_guide", { id, edit, folder });
export const saveScroll = (id: string, edit: Edit, folder: string) =>
  invoke<string>("save_scroll", { id, edit, folder });
export const saveDemo = (id: string, edit: Edit, folder: string) =>
  invoke<string>("save_demo", { id, edit, folder });
export const showInFolder = (path: string) =>
  invoke<void>("show_in_folder", { path });

export const openProjectsWindow = () => invoke<void>("open_projects_window");
/** Make a project from a video or picture; gives its ID. */
export const importProject = (path: string) =>
  invoke<string>("import_project", { path });
export const listProjects = () => invoke<ProjectInfo[]>("list_projects");
export const renameProject = (id: string, name: string) =>
  invoke<void>("rename_project", { id, name });
export const deleteProject = (id: string) =>
  invoke<void>("delete_project", { id });

/** Turn a path inside the app's data folder into a URL the window may load. */
export const assetUrl = (path: string) => convertFileSrc(path);

/** Run `handler` for every event with this name while mounted. */
export function useAppEvent<T>(name: string, handler: (payload: T) => void) {
  const latest = useRef(handler);
  latest.current = handler;
  useEffect(() => {
    const off = listen<T>(name, (event) => latest.current(event.payload));
    return () => void off.then((stop) => stop());
  }, [name]);
}

export const isMac = navigator.userAgent.includes("Mac");
export const isLinux = navigator.userAgent.includes("Linux");
