import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { Bookmark, Pause, Play, Square, Trash2 } from "lucide-react";

import {
  cancelRecording,
  markMoment,
  recordingStatus,
  stopRecording,
  togglePause,
  useAppEvent,
} from "@/lib/tauri";
import { clock } from "@/lib/time";
import { cn } from "@/lib/utils";
import type { RecordingStatus } from "@/types/app";

/** The floating bar shown while recording. */
export default function Controls() {
  const [status, setStatus] = useState<RecordingStatus | null>(null);
  const [asking, setAsking] = useState(false);
  const [marked, setMarked] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    // The page behind this window must not show through as a black box.
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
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
  const mark = () => {
    void markMoment();
    setMarked(true);
    window.setTimeout(() => setMarked(false), 600);
  };
  const stop = () => void run(stopRecording);
  const pause = () => void run(togglePause);
  useAppEvent("shortcut-stop", stop);
  useAppEvent("shortcut-pause", pause);
  useAppEvent("shortcut-mark", mark);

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
          <button type="button" className={cn(button, "bg-red-600 text-white hover:bg-red-500")} title="Stop (Ctrl/⌘ Shift 2)" aria-label="Stop" disabled={finishing} onClick={stop}>
            <Square className="size-3.5 fill-current" />
          </button>
          <span className="flex flex-1 items-center gap-2 pl-2">
            <span className={cn("size-2 rounded-full", paused || finishing ? "bg-white/40" : "bg-red-500")} />
            <span className="text-[13px] font-medium tabular-nums">
              {finishing ? "Finishing…" : clock((status?.elapsedMs ?? 0) / 1000)}
            </span>
            <span className="h-1 w-10 overflow-hidden rounded-full bg-white/15" aria-hidden>
              <span
                className="block h-full bg-emerald-400"
                style={{ width: `${Math.min(1, Math.sqrt(status?.micLevel ?? 0) * 1.4) * 100}%` }}
              />
            </span>
          </span>
          <button type="button" className={button} title="Pause or resume (Ctrl/⌘ Shift 3)" aria-label={paused ? "Resume" : "Pause"} disabled={finishing || busy} onClick={pause}>
            {paused ? <Play className="size-4 fill-current" /> : <Pause className="size-4 fill-current" />}
          </button>
          <button type="button" className={cn(button, marked && "text-amber-400")} title="Mark this moment (Ctrl/⌘ Shift 4)" aria-label="Mark this moment" disabled={finishing} onClick={mark}>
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
