import { useEffect, useState } from "react";
import { emit } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Bookmark, Pause, Pencil, Play, Square, Trash2 } from "lucide-react";

import { useSettings } from "@/hooks/useSettings";
import { INKS, INK_NAMES, savedInk, saveInk } from "@/lib/ink";
import { showKeys } from "@/lib/keys";
import {
  canDraw,
  cancelRecording,
  markMoment,
  recordingStatus,
  stopRecording,
  toggleDrawing,
  togglePause,
  useAppEvent,
} from "@/lib/tauri";
import { clock } from "@/lib/time";
import { cn } from "@/lib/utils";
import type { Action, RecordingStatus } from "@/types/app";

/** The floating bar shown while recording. */
export default function Controls() {
  const [status, setStatus] = useState<RecordingStatus | null>(null);
  const [asking, setAsking] = useState(false);
  const [marked, setMarked] = useState(false);
  const [busy, setBusy] = useState(false);
  const [drawable, setDrawable] = useState(false);

  useEffect(() => {
    // The page behind this window must not show through as a black box.
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    canDraw().then(setDrawable).catch(console.error);
    const timer = window.setInterval(() => {
      recordingStatus().then(setStatus).catch(console.error);
    }, 150);
    return () => window.clearInterval(timer);
  }, []);

  const run = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    try {
      await action();
    } catch (error) {
      console.error(error);
    } finally {
      setBusy(false);
    }
  };
  const mark = () => void markMoment().catch(console.error);
  // However it was asked for: here, with a shortcut or in the tray.
  useAppEvent("marked", () => {
    setMarked(true);
    window.setTimeout(() => setMarked(false), 600);
  });
  const stop = () => void run(stopRecording);
  const pause = () => void run(togglePause);
  const draw = () => {
    if (drawable) void run(toggleDrawing);
  };
  const { page } = useSettings();
  const keys = (action: Action) => {
    const set = page?.settings.shortcuts[action];
    return set && page.shortcutsWork && !page.taken.includes(action) ? ` (${showKeys(set)})` : "";
  };

  // The screen stopped arriving, for example because a display was unplugged.
  const failed = status?.failed && status.phase === "recording";
  useEffect(() => {
    if (failed) void stopRecording().catch(console.error);
  }, [failed]);

  const paused = status?.phase === "paused";
  const finishing = status?.phase === "finishing";
  const button =
    "grid size-9 place-items-center rounded-full text-white/80 transition-colors hover:bg-white/15 hover:text-white focus-visible:ring-2 focus-visible:ring-white focus-visible:outline-none disabled:opacity-40";

  return (
    <div
      className="flex h-screen cursor-grab items-center gap-1 rounded-full border border-white/15 bg-[#18181d] px-2.5 text-white select-none"
      onPointerDown={(event) => {
        if (!(event.target as HTMLElement).closest("button")) {
          void getCurrentWindow().startDragging();
        }
      }}
    >
      {asking ? (
        <>
          <span className="flex-1 pl-2 text-[12px]">Delete this recording?</span>
          <button type="button" className="rounded-full px-3 py-1.5 text-[12px] hover:bg-white/15" onClick={() => setAsking(false)}>
            Keep
          </button>
          <button type="button" className="rounded-full bg-red-600 px-3 py-1.5 text-[12px] font-medium hover:bg-red-500" onClick={() => void run(cancelRecording)}>
            Delete
          </button>
        </>
      ) : (
        <>
          <button type="button" className={cn(button, "bg-red-600 text-white hover:bg-red-500")} title={`Stop${keys("record")}`} aria-label="Stop" disabled={finishing} onClick={stop}>
            <Square className="size-3.5 fill-current" />
          </button>
          <span className="flex flex-1 items-center gap-2 pl-2">
            <span className={cn("size-2 rounded-full", paused || finishing ? "bg-white/40" : "bg-red-500")} />
            <span className="text-[13px] font-medium tabular-nums">
              {finishing ? "Finishing…" : clock((status?.elapsedMs ?? 0) / 1000)}
            </span>
            {status?.drawing ? (
              <span className="flex">
                {INKS.map((ink, i) => (
                  <button
                    key={ink}
                    type="button"
                    className="grid h-9 w-4.5 place-items-center rounded-full focus-visible:ring-2 focus-visible:ring-white focus-visible:outline-none"
                    title={`${INK_NAMES[i]} (${i + 1})`}
                    aria-label={INK_NAMES[i]}
                    aria-pressed={ink === savedInk()}
                    onClick={() => {
                      saveInk(ink);
                      void emit("ink", ink);
                    }}
                  >
                    <span
                      className={cn("size-3 rounded-full", ink === savedInk() && "ring-2 ring-white ring-offset-1 ring-offset-[#18181d]")}
                      style={{ background: ink }}
                    />
                  </button>
                ))}
              </span>
            ) : (
              <span className="h-1 w-10 overflow-hidden rounded-full bg-white/15" aria-hidden>
                <span
                  className="block h-full bg-emerald-400"
                  style={{ width: `${Math.min(1, Math.sqrt(status?.micLevel ?? 0) * 1.4) * 100}%` }}
                />
              </span>
            )}
          </span>
          <button type="button" className={button} title={`Pause or resume${keys("pause")}`} aria-label={paused ? "Resume" : "Pause"} disabled={finishing || busy} onClick={pause}>
            {paused ? <Play className="size-4 fill-current" /> : <Pause className="size-4 fill-current" />}
          </button>
          {drawable && (
            <button
              type="button"
              className={cn(button, status?.drawing && "bg-white text-black hover:bg-white/85 hover:text-black")}
              title={status?.drawing ? "Stop drawing (Esc)" : `Draw on the screen${keys("draw")}. Shift draws an arrow, Ctrl a box`}
              aria-label="Draw on the screen"
              aria-pressed={status?.drawing}
              disabled={finishing || busy}
              onClick={draw}
            >
              <Pencil className="size-4" />
            </button>
          )}
          <button type="button" className={cn(button, marked && "text-amber-400")} title={`Mark this moment${keys("mark")}`} aria-label="Mark this moment" disabled={finishing} onClick={mark}>
            <Bookmark className={cn("size-4", marked && "fill-current")} />
          </button>
          <button type="button" className={button} title="Delete this recording" aria-label="Delete this recording" disabled={finishing} onClick={() => setAsking(true)}>
            <Trash2 className="size-4" />
          </button>
        </>
      )}
    </div>
  );
}
