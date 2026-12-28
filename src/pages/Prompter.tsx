import { useEffect, useRef, useState } from "react";
import type { ReactNode } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { AArrowDown, AArrowUp, FlipHorizontal2, Pause, Pencil, Play, Rabbit, RotateCcw, Turtle, X } from "lucide-react";

import { isLinux, togglePrompter, useAppEvent } from "@/lib/tauri";
import { cn } from "@/lib/utils";

const KEY = "prompter";
const EMPTY = { text: "", size: 30, speed: 45, mirror: false };

function saved(): typeof EMPTY {
  try {
    return { ...EMPTY, ...JSON.parse(localStorage.getItem(KEY) ?? "{}") };
  } catch {
    return EMPTY;
  }
}

/** A script that scrolls by itself, kept on this computer only. */
export default function Prompter() {
  const [state, setState] = useState(saved);
  const [writing, setWriting] = useState(!state.text.trim());
  const [running, setRunning] = useState(false);
  const page = useRef<HTMLDivElement>(null);

  const set = (values: Partial<typeof EMPTY>) => {
    const next = { ...state, ...values };
    setState(next);
    localStorage.setItem(KEY, JSON.stringify(next));
  };

  // Scrolling starts and stops together with the recording.
  useAppEvent<string>("recording-changed", (phase) => {
    if (state.text.trim()) setWriting(false);
    setRunning(phase === "recording" && !!state.text.trim());
  });

  useEffect(() => {
    if (!running || writing) return;
    let last = performance.now();
    // Browsers round scroll positions, which would swallow slow speeds.
    let at = page.current?.scrollTop ?? 0;
    let frame = requestAnimationFrame(function step(now) {
      const element = page.current;
      if (!element) return;
      if (Math.abs(element.scrollTop - at) > 2) at = element.scrollTop;
      at += ((now - last) / 1000) * state.speed;
      last = now;
      element.scrollTop = at;
      if (at >= element.scrollHeight - element.clientHeight) setRunning(false);
      else frame = requestAnimationFrame(step);
    });
    return () => cancelAnimationFrame(frame);
  }, [running, writing, state.speed]);

  const button = (label: string, icon: ReactNode, action: () => void, on = false) => (
    <button
      type="button"
      title={label}
      aria-label={label}
      onClick={action}
      className={cn(
        "grid size-8 place-items-center rounded-md text-white/70 hover:bg-white/15 hover:text-white focus-visible:ring-2 focus-visible:ring-white focus-visible:outline-none [&_svg]:size-4",
        on && "bg-white/15 text-white",
      )}
    >
      {icon}
    </button>
  );

  return (
    <div className="flex h-screen flex-col bg-[#0b0b0e] text-white">
      <div
        className="flex h-11 shrink-0 cursor-grab items-center gap-0.5 border-b border-white/10 px-2 select-none"
        onPointerDown={(event) => {
          if (!(event.target as HTMLElement).closest("button")) void getCurrentWindow().startDragging();
        }}
      >
        {writing ? (
          <button
            type="button"
            disabled={!state.text.trim()}
            onClick={() => setWriting(false)}
            className="rounded-md bg-[#7C3AED] px-3 py-1.5 text-[12px] font-medium disabled:opacity-40"
          >
            Done
          </button>
        ) : (
          <>
            {button(running ? "Pause" : "Scroll", running ? <Pause /> : <Play />, () => setRunning(!running))}
            {button("Back to the start", <RotateCcw />, () => page.current?.scrollTo({ top: 0 }))}
            {button("Slower", <Turtle />, () => set({ speed: Math.max(10, state.speed - 8) }))}
            {button("Faster", <Rabbit />, () => set({ speed: Math.min(240, state.speed + 8) }))}
            {button("Edit the script", <Pencil />, () => {
              setRunning(false);
              setWriting(true);
            })}
          </>
        )}
        <span className="flex-1" />
        {button("Smaller text", <AArrowDown />, () => set({ size: Math.max(16, state.size - 4) }))}
        {button("Larger text", <AArrowUp />, () => set({ size: Math.min(80, state.size + 4) }))}
        {button("Mirror, for prompter glass", <FlipHorizontal2 />, () => set({ mirror: !state.mirror }), state.mirror)}
        {button("Close", <X />, () => void togglePrompter())}
      </div>
      {writing && isLinux && (
        <p className="shrink-0 border-b border-white/10 px-5 py-2 text-[11px] text-white/60">
          On Linux this window appears in the video if it is over the part you record.
        </p>
      )}
      {writing ? (
        <textarea
          autoFocus
          aria-label="Script"
          placeholder="Paste or write what you want to say. It scrolls by itself while you record."
          className="min-h-0 flex-1 resize-none bg-transparent p-5 text-[16px] leading-relaxed outline-none"
          value={state.text}
          onChange={(event) => set({ text: event.target.value })}
        />
      ) : (
        <div
          ref={page}
          className="min-h-0 flex-1 overflow-y-auto px-6"
          style={{ transform: state.mirror ? "scaleX(-1)" : undefined }}
        >
          <p className="pt-6 pb-[80vh] font-medium whitespace-pre-wrap" style={{ fontSize: state.size, lineHeight: 1.4 }}>
            {state.text}
          </p>
        </div>
      )}
    </div>
  );
}
