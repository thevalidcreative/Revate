import { useEffect, useRef, useState } from "react";
import type { PointerEvent as ReactPointerEvent, RefObject } from "react";

import { drag } from "@/components/editor/Timeline";
import { cn } from "@/lib/utils";
import type { Rect } from "@/types/app";

/** The preview picture, with an optional box on top to move and resize. */
export function Stage({
  canvas,
  width,
  height,
  box,
  onBox,
  camera,
  onCamera,
  onPick,
}: {
  canvas: RefObject<HTMLCanvasElement>;
  width: number;
  height: number;
  /** As fractions of the picture. Sizes may be negative (arrows). */
  box: (Rect & { directional?: boolean; crop?: boolean }) | null;
  onBox: (box: Rect) => void;
  /** Centre and size of the webcam bubble, when it can be dragged. */
  camera: { x: number; y: number; size: number } | null;
  onCamera: (x: number, y: number) => void;
  /** Called with a point while choosing where to zoom. */
  onPick: ((x: number, y: number) => void) | null;
}) {
  const area = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState({ width: 0, height: 0 });
  useEffect(() => {
    const element = area.current;
    if (!element) return;
    const observer = new ResizeObserver(() =>
      setRoom({ width: element.clientWidth, height: element.clientHeight }),
    );
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const fit = Math.min(room.width / width, room.height / height) || 0;
  const w = width * fit;
  const h = height * fit;

  const grab =
    (left: boolean, top: boolean, right: boolean, bottom: boolean) =>
    (event: ReactPointerEvent) => {
      if (!box) return;
      const { x, y, width: bw, height: bh, directional, crop } = box;
      drag(event, (px, py) => {
        const dx = px / w;
        const dy = py / h;
        let x0 = x + (left ? dx : 0);
        let y0 = y + (top ? dy : 0);
        let x1 = x + bw + (right ? dx : 0);
        let y1 = y + bh + (bottom ? dy : 0);
        if (!directional) {
          const least = 0.02;
          if (x1 - x0 < least) [x0, x1] = left ? [x1 - least, x1] : [x0, x0 + least];
          if (y1 - y0 < least) [y0, y1] = top ? [y1 - least, y1] : [y0, y0 + least];
        }
        if (crop) {
          if (left && right) {
            const shift = Math.max(-x0, Math.min(0, 1 - x1));
            const lift = Math.max(-y0, Math.min(0, 1 - y1));
            [x0, x1, y0, y1] = [x0 + shift, x1 + shift, y0 + lift, y1 + lift];
          }
          [x0, y0] = [Math.max(0, x0), Math.max(0, y0)];
          [x1, y1] = [Math.min(1, x1), Math.min(1, y1)];
        }
        onBox({ x: x0, y: y0, width: x1 - x0, height: y1 - y0 });
      });
    };

  const outline = box && {
    left: Math.min(box.x, box.x + box.width) * w,
    top: Math.min(box.y, box.y + box.height) * h,
    width: Math.abs(box.width) * w,
    height: Math.abs(box.height) * h,
  };
  const bubble = camera && camera.size * Math.min(w, h);

  return (
    <div ref={area} className="relative min-h-0 flex-1">
      <div
        className="absolute top-1/2 left-1/2 -translate-x-1/2 -translate-y-1/2"
        style={{ width: w, height: h }}
      >
        <canvas ref={canvas} className="size-full rounded-lg shadow-2xl shadow-black/60" />

        {camera && bubble && !onPick && (
          <div
            title="Drag to move the webcam"
            className="absolute cursor-move rounded-full hover:ring-2 hover:ring-white/70"
            style={{
              width: bubble,
              height: bubble,
              left: camera.x * w - bubble / 2,
              top: camera.y * h - bubble / 2,
            }}
            onPointerDown={(event) =>
              drag(event, (dx, dy) =>
                onCamera(
                  Math.min(1, Math.max(0, camera.x + dx / w)),
                  Math.min(1, Math.max(0, camera.y + dy / h)),
                ),
              )
            }
          />
        )}

        {onPick && (
          <button
            type="button"
            aria-label="Choose where to zoom"
            className="absolute inset-0 cursor-crosshair rounded-lg ring-2 ring-[#8B5CF6]"
            onClick={(event) => {
              const bounds = event.currentTarget.getBoundingClientRect();
              onPick(
                (event.clientX - bounds.left) / bounds.width,
                (event.clientY - bounds.top) / bounds.height,
              );
            }}
          />
        )}

        {box && outline && (
          <>
            {box.crop && (
              <div className="pointer-events-none absolute inset-0 overflow-hidden rounded-lg">
                <div className="absolute shadow-[0_0_0_9999px_rgba(0,0,0,0.6)]" style={outline} />
              </div>
            )}
            <div
              className="absolute cursor-move border-2 border-[#8B5CF6]"
              style={outline}
              onPointerDown={grab(true, true, true, true)}
            />
            {(box.directional
              ? ([
                  [true, true, false, false],
                  [false, false, true, true],
                ] as const)
              : ([
                  [true, true, false, false],
                  [false, true, true, false],
                  [true, false, false, true],
                  [false, false, true, true],
                ] as const)
            ).map(([left, top, right, bottom], i) => (
              <span
                key={i}
                className={cn(
                  "absolute size-3.5 -translate-1/2 rounded-full border-2 border-[#8B5CF6] bg-white",
                  left === top ? "cursor-nwse-resize" : "cursor-nesw-resize",
                )}
                style={{
                  left: (left ? box.x : box.x + box.width) * w,
                  top: (top ? box.y : box.y + box.height) * h,
                }}
                onPointerDown={grab(left, top, right, bottom)}
              />
            ))}
          </>
        )}
      </div>
    </div>
  );
}
