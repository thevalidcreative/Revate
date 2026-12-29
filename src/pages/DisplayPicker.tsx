import { useEffect, useState } from "react";

import { closePickers, displayChosen, listDisplays } from "@/lib/tauri";
import type { DisplayRect, Rect } from "@/types/app";

/** Shorter drags count as a click. */
const CLICK = 12;

/**
 * Covers one display: click to record all of it, drag to record a part.
 */
export default function DisplayPicker({ index }: { index: number }) {
  const [display, setDisplay] = useState<DisplayRect | null>(null);
  const [from, setFrom] = useState<{ x: number; y: number } | null>(null);
  const [to, setTo] = useState({ x: 0, y: 0 });

  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    listDisplays()
      .then((all) => setDisplay(all.find((d) => d.index === index) ?? null))
      .catch(console.error);
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") void closePickers();
      if (event.key === "Enter") void displayChosen(index, null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [index]);

  // Physical pixels per CSS pixel, measured rather than assumed.
  const scale = display ? display.width / window.innerWidth : window.devicePixelRatio;
  const box: Rect | null = from && {
    x: Math.min(from.x, to.x),
    y: Math.min(from.y, to.y),
    width: Math.abs(to.x - from.x),
    height: Math.abs(to.y - from.y),
  };
  const dragged = box !== null && (box.width > CLICK || box.height > CLICK);

  const finish = () => {
    if (!box) return;
    setFrom(null);
    const px = (v: number) => Math.round(v * scale);
    const area = dragged
      ? { x: px(box.x), y: px(box.y), width: px(box.width), height: px(box.height) }
      : null;
    displayChosen(index, area).catch(console.error);
  };

  return (
    <div
      className="fixed inset-0 cursor-crosshair overflow-hidden text-white select-none"
      style={{ background: dragged ? "transparent" : "rgba(0,0,0,0.45)" }}
      onPointerDown={(event) => {
        event.currentTarget.setPointerCapture(event.pointerId);
        setFrom({ x: event.clientX, y: event.clientY });
        setTo({ x: event.clientX, y: event.clientY });
      }}
      onPointerMove={(event) => setTo({ x: event.clientX, y: event.clientY })}
      onPointerUp={finish}
    >
      {dragged ? (
        <div
          className="absolute border-2 border-[#8B5CF6] shadow-[0_0_0_9999px_rgba(0,0,0,0.5)]"
          style={{ left: box.x, top: box.y, width: box.width, height: box.height }}
        >
          <span className="absolute top-2 left-2 rounded-md bg-black/80 px-2 py-1 text-[12px] tabular-nums">
            {Math.round(box.width * scale)} × {Math.round(box.height * scale)}
          </span>
        </div>
      ) : (
        <div className="pointer-events-none absolute inset-0 grid place-items-center">
          <div className="rounded-2xl bg-black/75 px-8 py-6 text-center">
            <p className="text-[18px] font-semibold">Click to record this screen</p>
            <p className="mt-1 text-[14px] text-white/80">or drag to record part of it</p>
            <p className="mt-4 text-[12px] text-white/60">
              {display && `${display.name} · ${display.width} × ${display.height} · `}Esc to cancel
            </p>
          </div>
        </div>
      )}
    </div>
  );
}
