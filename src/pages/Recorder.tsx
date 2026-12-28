import { useCallback, useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import {
  AppWindow,
  Camera,
  Circle,
  Crop,
  FolderOpen,
  Image as ImageIcon,
  Mic,
  Monitor,
  ScrollText,
  TriangleAlert,
  Volume2,
} from "lucide-react";
import { toast } from "sonner";

import { Choice, selectClass } from "@/components/editor/controls";
import { AppShell } from "@/components/Layout/AppShell";
import { Button } from "@/components/ui/button";
import { Toaster } from "@/components/ui/sonner";
import {
  listCameras,
  listDisplays,
  listMicrophones,
  listSystemAudio,
  listWindows,
  openPicker,
  openProjectsWindow,
  rememberChoice,
  startRecording,
  takePicture,
  togglePrompter,
  shareScreen,
  stopRecording,
  stopSharing,
  systemCheck,
  useAppEvent,
} from "@/lib/tauri";
import { useNotice } from "@/hooks/useNotice";
import { useSettings } from "@/hooks/useSettings";
import { showKeys } from "@/lib/keys";
import { cn } from "@/lib/utils";
import type { Device, DisplayRect, Rect, SystemCheck, WindowInfo } from "@/types/app";

type Source = "display" | "window" | "area";

interface Choices {
  source: Source;
  display: number;
  area: Rect | null;
  mic: string;
  systemAudio: string;
  camera: string;
  fps: number;
  countdown: number;
}

const CHOICES_KEY = "revate.recorder";
const DEFAULTS: Choices = { source: "display", display: 0, area: null, mic: "", systemAudio: "", camera: "", fps: 60, countdown: 3 };

function savedChoices(): Choices {
  try {
    return { ...DEFAULTS, ...JSON.parse(localStorage.getItem(CHOICES_KEY) ?? "{}") };
  } catch {
    return DEFAULTS;
  }
}

export default function Recorder() {
  const [check, setCheck] = useState<SystemCheck | null>(null);
  const [displays, setDisplays] = useState<DisplayRect[]>([]);
  const [windows, setWindows] = useState<WindowInfo[]>([]);
  const [mics, setMics] = useState<Device[]>([]);
  const [systemAudio, setSystemAudio] = useState<Device[]>([]);
  const [cameras, setCameras] = useState<Device[]>([]);

  const [windowId, setWindowId] = useState<number | null>(null);
  const [choices, setChoices] = useState(savedChoices);
  const { display, area } = choices;
  const [counting, setCounting] = useState<number | null>(null);
  const [starting, setStarting] = useState(false);
  const [recording, setRecording] = useState(false);

  const load = useCallback(() => {
    // Each list fails on its own: no microphone must not hide the displays.
    const fill = <T,>(request: Promise<T>, set: (value: T) => void) =>
      void request.then(set).catch(console.error);
    fill(systemCheck(), setCheck);
    fill(listDisplays(), setDisplays);
    fill(listWindows(), setWindows);
    fill(listMicrophones(), setMics);
    fill(listSystemAudio(), setSystemAudio);
    fill(listCameras(), setCameras);
  }, []);
  useEffect(() => {
    load();
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, [load]);

  const choose = (update: Partial<Choices>) => {
    const next = { ...choices, ...update };
    setChoices(next);
    localStorage.setItem(CHOICES_KEY, JSON.stringify(next));
  };

  useAppEvent<{ index: number; area: Rect | null }>("display-chosen", (picked) => {
    choose({ display: picked.index, area: picked.area, source: picked.area ? "area" : "display" });
  });
  useNotice();
  useAppEvent<string>("recording-changed", (phase) => {
    setRecording(phase === "recording" || phase === "paused");
    if (phase === "idle") setStarting(false);
    // Started from the tray in the meantime.
    else setCounting(null);
  });

  const available = (devices: Device[], id: string) =>
    devices.some((device) => device.id === id) ? id : null;

  const wayland = check?.wayland ?? false;
  // Wayland leaves choosing a part to the editor.
  const source = wayland && choices.source === "area" ? "display" : choices.source;
  const chosen = displays.find((d) => d.index === display) ?? displays[0];
  // The desktop asks what to record first, so the countdown leads straight to it.
  const countDown = async () => {
    if (wayland) {
      setStarting(true);
      try {
        await shareScreen(source === "window");
      } catch (error) {
        toast.error(String(error));
        return;
      } finally {
        setStarting(false);
      }
    }
    setCounting(choices.countdown);
  };
  const cancelCountdown = () => {
    setCounting(null);
    if (wayland) void stopSharing().catch(console.error);
  };

  const options = () => ({
    displayIndex: chosen?.index ?? 0,
    area: source === "area" ? area : null,
    windowId: source === "window" ? windowId : null,
    window: source === "window",
    mic: available(mics, choices.mic),
    systemAudio: available(systemAudio, choices.systemAudio),
    camera: available(cameras, choices.camera),
    fps: choices.fps,
  });
  const begin = async () => {
    setStarting(true);
    try {
      await startRecording(options());
    } catch (error) {
      toast.error(String(error), { duration: 12000 });
      setStarting(false);
    }
  };

  const photograph = async () => {
    setStarting(true);
    try {
      if (wayland) await shareScreen(source === "window");
      await takePicture(options());
    } catch (error) {
      toast.error(String(error), { duration: 12000 });
    } finally {
      setStarting(false);
    }
  };

  // Count down, then start. The ref keeps the timer on the newest choices.
  const beginRef = useRef(begin);
  beginRef.current = begin;
  useEffect(() => {
    if (counting === null) return;
    if (counting === 0) {
      setCounting(null);
      void beginRef.current();
      return;
    }
    const timer = window.setTimeout(() => setCounting(counting - 1), 1000);
    return () => window.clearTimeout(timer);
  }, [counting]);

  const blocked = check && !check.ffmpeg;
  const ready =
    !blocked &&
    (wayland ||
      (displays.length > 0 &&
        (source !== "window" || windows.some((w) => w.id === windowId)) &&
        (source !== "area" || area !== null)));

  // The tray and shortcuts start with the same choices. They leave out devices
  // that are not connected themselves, so the saved ones are passed on as they are.
  const choice = JSON.stringify(
    ready
      ? {
          ...options(),
          mic: choices.mic || null,
          systemAudio: choices.systemAudio || null,
          camera: choices.camera || null,
        }
      : null,
  );
  const loaded = check !== null && (wayland || displays.length > 0);
  useEffect(() => {
    if (loaded) void rememberChoice(JSON.parse(choice)).catch(console.error);
  }, [loaded, choice]);
  const { page } = useSettings();
  const stopKeys = page?.shortcutsWork && !page.taken.includes("record") && page.settings.shortcuts.record;

  return (
    <AppShell
      toolbar={
        <>
        <Button
          variant="ghost"
          size="sm"
          title="Read a script while you record"
          onClick={() => void togglePrompter().catch((e) => toast.error(String(e)))}
        >
          <ScrollText /> Teleprompter
        </Button>
        <Button
          variant="ghost"
          size="sm"
          onClick={() => void openProjectsWindow().catch((e) => toast.error(String(e)))}
        >
          <FolderOpen /> Projects
        </Button>
        </>
      }
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-6 py-6">
        <div className="mx-auto flex w-full max-w-xl flex-col gap-6">
          {blocked && (
            <p role="alert" className="flex gap-2.5 rounded-lg border border-amber-500/40 bg-amber-500/10 p-3 text-[12px]">
              <TriangleAlert className="size-4 shrink-0 text-amber-400" />
              FFmpeg is missing. Install it, then restart Revate.
            </p>
          )}

          <section>
            <h1 className="mb-2.5 text-[13px] font-semibold">What to record</h1>
            <div className={cn("grid gap-2.5", wayland ? "grid-cols-2" : "grid-cols-3")} role="radiogroup" aria-label="What to record">
              {(
                [
                  ["display", "Whole screen", Monitor],
                  ["window", "Window", AppWindow],
                  ["area", "Part of the screen", Crop],
                ] as const
              ).filter(([id]) => !wayland || id !== "area").map(([id, label, Icon]) => (
                <button
                  key={id}
                  type="button"
                  role="radio"
                  aria-checked={source === id}
                  onClick={() => {
                    choose({ source: id });
                    if (id === "area") openPicker().catch((e) => toast.error(String(e)));
                  }}
                  className={cn(
                    "flex h-24 flex-col items-center justify-center gap-2.5 rounded-xl border text-[12px] font-medium transition-colors focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
                    source === id
                      ? "border-[#8B5CF6] bg-[#8B5CF6]/10"
                      : "border-border text-muted-foreground hover:bg-secondary/50 hover:text-foreground",
                  )}
                >
                  <Icon className="size-5" />
                  {label}
                </button>
              ))}
            </div>

            {wayland && (
              <p className="mt-2.5 text-[12px] text-muted-foreground">
                Your desktop asks which {source === "window" ? "window" : "screen"} when you start.
                {source === "display" && " To keep only a part of it, crop the video in the editor."}
              </p>
            )}
            {!wayland && <div className="mt-2.5 text-[12px]">
              {source === "display" &&
                (displays.length > 1 ? (
                  <select
                    aria-label="Screen"
                    className={selectClass}
                    value={chosen?.index}
                    onChange={(event) => choose({ display: Number(event.target.value) })}
                  >
                    {displays.map((d) => (
                      <option key={d.index} value={d.index}>
                        {d.name} ({d.width} × {d.height})
                      </option>
                    ))}
                  </select>
                ) : (
                  chosen && (
                    <p className="text-muted-foreground">
                      {chosen.width} × {chosen.height}
                    </p>
                  )
                ))}
              {source === "window" && (
                <>
                  <select
                    aria-label="Window"
                    className={selectClass}
                    value={windowId ?? ""}
                    onChange={(event) => setWindowId(Number(event.target.value))}
                  >
                    <option value="" disabled>
                      {windows.length ? "Choose a window" : "No windows found"}
                    </option>
                    {windows.map((w) => (
                      <option key={w.id} value={w.id}>
                        {w.app}: {w.title}
                      </option>
                    ))}
                  </select>
                  <p className="mt-1.5 text-muted-foreground">
                    Records the place where the window is now, so keep it still and in front.
                  </p>
                </>
              )}
              {source === "area" && (
                <div className="flex items-center justify-between text-muted-foreground">
                  {area ? `${area.width} × ${area.height}` : "Drag on the screen to choose"}
                  <Button variant="outline" size="xs" onClick={() => openPicker().catch((e) => toast.error(String(e)))}>
                    Choose again
                  </Button>
                </div>
              )}
            </div>}
          </section>

          <section className="flex flex-col gap-2.5">
            <h2 className="text-[13px] font-semibold">Sound and webcam</h2>
            <DeviceRow icon={<Mic />} label="Microphone" devices={mics} value={choices.mic} onChange={(mic) => choose({ mic })} />
            <DeviceRow icon={<Volume2 />} label="Computer audio" devices={systemAudio} value={choices.systemAudio} onChange={(systemAudio) => choose({ systemAudio })} />
            <DeviceRow icon={<Camera />} label="Webcam" devices={cameras} value={choices.camera} onChange={(camera) => choose({ camera })} />
          </section>

          <section className="grid grid-cols-2 gap-4">
            <Choice
              label="Frames per second"
              value={choices.fps}
              options={[30, 60].map((value) => ({ value, label: value }))}
              onChange={(fps) => choose({ fps })}
            />
            <Choice
              label="Countdown"
              value={choices.countdown}
              options={[0, 3, 5, 10].map((value) => ({ value, label: value ? `${value}s` : "Off" }))}
              onChange={(countdown) => choose({ countdown })}
            />
          </section>
        </div>
      </div>

      <footer className="flex shrink-0 flex-col items-center gap-2 border-t border-border py-4">
        {/* Normally the floating bar stops a recording; this is the way out if
            that bar could not open. */}
        <div className="flex items-center gap-2.5">
        <Button
          size="lg"
          disabled={!recording && (!ready || starting || counting !== null)}
          onClick={() =>
            recording
              ? void stopRecording().catch((e) => toast.error(String(e)))
              : void countDown()
          }
          className="h-11 rounded-full bg-[#7C3AED] px-7 text-white hover:bg-[#6D28D9]"
        >
          <Circle className="size-3.5 fill-current" />
          {recording ? "Stop recording" : starting ? "Starting…" : "Start recording"}
        </Button>
        <Button
          variant="outline"
          size="icon-lg"
          className="size-11 rounded-full"
          title="Take a screenshot"
          aria-label="Take a screenshot"
          disabled={recording || !ready || starting || counting !== null}
          onClick={() => void photograph()}
        >
          <ImageIcon />
        </Button>
        </div>
        <p className="text-[11px] text-muted-foreground">
          {wayland
            ? "Stop from the recording bar or your desktop’s screen sharing menu"
            : stopKeys
              ? `Start or stop from any app with ${showKeys(stopKeys)}`
              : "Stop from the recording bar"}
        </p>
      </footer>

      {counting !== null && counting > 0 && (
        <button
          type="button"
          autoFocus
          className="fixed inset-0 z-40 grid place-items-center bg-black/80 outline-none"
          onClick={cancelCountdown}
          onKeyDown={(event) => event.key === "Escape" && cancelCountdown()}
        >
          <span className="text-center">
            <span role="timer" className="block text-[120px] leading-none font-semibold tabular-nums">
              {counting}
            </span>
            <span className="mt-4 block text-[13px] text-muted-foreground">Click to cancel</span>
          </span>
        </button>
      )}
      <Toaster />
    </AppShell>
  );
}

function DeviceRow({
  icon,
  label,
  devices,
  value,
  onChange,
}: {
  icon: ReactNode;
  label: string;
  devices: Device[];
  value: string;
  onChange: (id: string) => void;
}) {
  const known = devices.some((device) => device.id === value);
  return (
    <label className="flex items-center gap-3 text-[12px] [&_svg]:size-4 [&_svg]:text-muted-foreground">
      {icon}
      <span className="w-28 shrink-0">{label}</span>
      <select
        className={selectClass}
        value={known ? value : ""}
        disabled={devices.length === 0}
        onChange={(event) => onChange(event.target.value)}
      >
        <option value="">{devices.length ? "Off" : "None found"}</option>
        {devices.map((device) => (
          <option key={device.id} value={device.id}>
            {device.name}
          </option>
        ))}
      </select>
    </label>
  );
}
