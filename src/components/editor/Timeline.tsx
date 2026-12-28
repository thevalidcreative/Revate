import { useEffect, useMemo, useRef, useState } from "react";
import type { PointerEvent as ReactPointerEvent, ReactNode } from "react";
import { Bookmark } from "lucide-react";

import { clipLength, clock, lineLength, lineStart, toOutput, toSource } from "@/lib/time";
import { cn } from "@/lib/utils";
import type { Edit, ProjectData, Zoom } from "@/types/app";

export type Selection = {
  kind: "clip" | "zoom" | "scene" | "overlay" | "cue" | "line";
  index: number;
} | null;

/** Which part of an item is being dragged. */
export type Grip = "start" | "end" | "move";

interface Props {
  project: ProjectData;
  edit: Edit;
  zooms: Zoom[];
  levels: number[];
  duration: number;
  time: number;
  scale: number;
  selection: Selection;
  onSelect: (selection: Selection) => void;
  onSeek: (time: number) => void;
  /** Move an item's edges to these recording times. */
  onRange: (
    kind: "zoom" | "scene" | "overlay" | "cue",
    index: number,
    start: number,
    end: number,
  ) => void;
  /** Start a line of the voiceover at this recording time. */
  onLine: (index: number, start: number) => void;
  onTrim: (index: number, grip: "start" | "end", source: number) => void;
}

const LABELS: Record<string, string> = {
  text: "Text",
  arrow: "Arrow",
  box: "Box",
  spotlight: "Spotlight",
  blur: "Blur",
  pixelate: "Pixelate",
  hide: "Hidden",
  image: "Picture",
};

const SCENES: Record<string, string> = {
  normal: "3D view",
  camera: "Webcam only",
  split: "Side by side",
  screen: "No webcam",
};

/** Spread items over as few rows as possible without any overlapping. */
function rows(items: { start: number; end: number }[]): number[][] {
  const order = items.map((_, i) => i).sort((a, b) => items[a].start - items[b].start);
  const out: number[][] = [];
  for (const index of order) {
    const free = out.find((row) => items[row[row.length - 1]].end <= items[index].start);
    if (free) free.push(index);
    else out.push([index]);
  }
  return out;
}

/** Follow the pointer until it is released. */
export function drag(
  event: ReactPointerEvent,
  move: (dx: number, dy: number) => void,
) {
  event.preventDefault();
  event.stopPropagation();
  const { clientX, clientY } = event;
  const onMove = (next: PointerEvent) =>
    move(next.clientX - clientX, next.clientY - clientY);
  const onUp = () => {
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
    window.removeEventListener("pointercancel", onUp);
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
  window.addEventListener("pointercancel", onUp);
}

export function Timeline(props: Props) {
  const { project, edit, zooms, duration, time, scale, selection } = props;
  const box = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState(800);
  useEffect(() => {
    const element = box.current;
    if (!element) return;
    const observer = new ResizeObserver(() => setRoom(element.clientWidth - 32));
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  const width = Math.max(200, room * scale);
  const perSecond = width / Math.max(duration, 0.1);
  const { clips } = edit;

  // Keep the playhead in view while playing.
  useEffect(() => {
    const element = box.current;
    if (!element || scale === 1) return;
    const x = time * perSecond;
    if (x < element.scrollLeft || x > element.scrollLeft + room - 40) {
      element.scrollLeft = x - 80;
    }
  }, [time, perSecond, room, scale]);

  const ticks = useMemo(() => {
    const steps = [0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600];
    const step = steps.find((s) => s * perSecond >= 70) ?? 1200;
    return Array.from({ length: Math.floor(duration / step) + 1 }, (_, i) => i * step);
  }, [duration, perSecond]);

  const scrub = (event: ReactPointerEvent<HTMLDivElement>) => {
    const from = event.clientX - event.currentTarget.getBoundingClientRect().left;
    props.onSeek(from / perSecond);
    drag(event, (dx) => props.onSeek((from + dx) / perSecond));
  };

  const item = (
    kind: "zoom" | "scene" | "overlay" | "cue",
    index: number,
    range: { start: number; end: number },
    label: ReactNode,
    color: string,
  ) => {
    const spans = toOutput(clips, range.start, range.end);
    if (spans.length === 0) return null;
    const from = spans[0][0];
    const to = spans[spans.length - 1][1];
    const begin = (grip: Grip) => (event: ReactPointerEvent) => {
      props.onSelect({ kind, index });
      drag(event, (dx) => {
        const shift = dx / perSecond;
        const a = grip === "end" ? from : Math.max(0, from + shift);
        const b = grip === "start" ? to : Math.min(duration, to + shift);
        if (b - a >= 0.15) {
          props.onRange(kind, index, toSource(clips, a), toSource(clips, b));
        }
      });
    };
    return (
      <Block
        key={`${kind}${index}`}
        left={from * perSecond}
        width={(to - from) * perSecond}
        selected={selection?.kind === kind && selection.index === index}
        color={color}
        onGrip={begin}
        onFocus={() => props.onSelect({ kind, index })}
      >
        {label}
      </Block>
    );
  };

  const lines = edit.voiceover.flatMap((line, index) => {
    const start = lineStart(clips, line);
    return start === undefined
      ? []
      : [{ index, start, end: Math.min(duration, start + lineLength(line)) }];
  });

  let at = 0;
  return (
    <div
      ref={box}
      className="relative max-h-[38vh] overflow-auto px-4 pb-3 select-none"
      onPointerDown={() => props.onSelect(null)}
    >
      <div className="relative" style={{ width }}>
        <div
          className="relative h-6 cursor-pointer border-b border-border"
          onPointerDown={scrub}
        >
          {ticks.map((tick) => (
            <span
              key={tick}
              className="pointer-events-none absolute bottom-0.5 border-l border-border pl-1 text-[10px] tabular-nums text-muted-foreground"
              style={{ left: tick * perSecond }}
            >
              {clock(tick, perSecond > 140)}
            </span>
          ))}
          {project.markers.flatMap((marker) =>
            toOutput(clips, marker, marker).map(([x]) => (
              <button
                key={marker}
                type="button"
                title="Marked while recording"
                aria-label={`Go to marker at ${clock(x)}`}
                onPointerDown={(event) => event.stopPropagation()}
                onClick={() => props.onSeek(x)}
                className="absolute top-0 -ml-1.5 text-amber-400"
                style={{ left: x * perSecond }}
              >
                <Bookmark className="size-3 fill-current" />
              </button>
            )),
          )}
        </div>

        <Track>
          {clips.map((clip, index) => {
            const left = at * perSecond;
            const length = clipLength(clip);
            at += length;
            const grip = (which: Grip) => (event: ReactPointerEvent) => {
              props.onSelect({ kind: "clip", index });
              if (which === "move") {
                event.stopPropagation();
                return;
              }
              drag(event, (dx) =>
                props.onTrim(
                  index,
                  which,
                  clip[which] + (dx / perSecond) * clip.speed,
                ),
              );
            };
            return (
              <Block
                key={index}
                left={left}
                width={length * perSecond}
                selected={selection?.kind === "clip" && selection.index === index}
                color="bg-[#3b3566] text-white/90"
                tall
                onGrip={grip}
                onFocus={() => props.onSelect({ kind: "clip", index })}
              >
                <Wave levels={props.levels} start={clip.start} end={clip.end} />
                <span className="relative">
                  {[
                    index > 0 && clip.transition !== "cut" && "⇄",
                    clip.speed !== 1 && `${clip.speed}×`,
                    clip.muted && "Muted",
                  ]
                    .filter(Boolean)
                    .join(" ")}
                </span>
              </Block>
            );
          })}
          {project.clicks.flatMap((click) =>
            toOutput(clips, click, click).map(([x]) => (
              <span
                key={click}
                className="pointer-events-none absolute bottom-1 size-1 -translate-x-1/2 rounded-full bg-white/70"
                style={{ left: x * perSecond }}
              />
            )),
          )}
        </Track>

        <Track label={zooms.length === 0 ? "Zooms appear here" : undefined}>
          {zooms.map((zoom, index) =>
            item(
              "zoom",
              index,
              zoom,
              `${zoom.level.toFixed(1)}× zoom`,
              "bg-[#7c5cff] text-white",
            ),
          )}
        </Track>

        {edit.scenes.length > 0 && (
          <Track>
            {edit.scenes.map((scene, index) =>
              item("scene", index, scene, SCENES[scene.layout] ?? "Scene", "bg-sky-700 text-white"),
            )}
          </Track>
        )}

        {rows(edit.overlays).map((row, i) => (
          <Track key={i}>
            {row.map((index) => {
              const overlay = edit.overlays[index];
              return item(
                "overlay",
                index,
                overlay,
                overlay.kind === "text" && overlay.text
                  ? overlay.text
                  : LABELS[overlay.kind],
                overlay.source === "secret"
                  ? "bg-rose-700 text-white"
                  : "bg-teal-700 text-white",
              );
            })}
          </Track>
        ))}

        {edit.captions.cues.length > 0 && (
          <Track>
            {edit.captions.cues.map((cue, index) =>
              item("cue", index, cue, cue.text, "bg-amber-800 text-white"),
            )}
          </Track>
        )}

        {rows(lines).map((row, i) => (
          <Track key={`line${i}`}>
            {row.map((at) => {
              const { start, end, index } = lines[at];
              const line = edit.voiceover[index];
              return (
                <Block
                  key={index}
                  left={start * perSecond}
                  width={(end - start) * perSecond}
                  selected={selection?.kind === "line" && selection.index === index}
                  color={cn(
                    "bg-emerald-700 text-white",
                    !line.file && "bg-emerald-950 text-emerald-200 outline-1 -outline-offset-1 outline-dashed outline-emerald-500",
                  )}
                  fixed
                  onGrip={() => (event) => {
                    props.onSelect({ kind: "line", index });
                    drag(event, (dx) => {
                      const next = Math.min(Math.max(0, start + dx / perSecond), Math.max(0, duration - 0.1));
                      props.onLine(index, toSource(clips, next));
                    });
                  }}
                  onFocus={() => props.onSelect({ kind: "line", index })}
                >
                  <span className="min-w-0 truncate">{line.text || "Empty line"}</span>
                </Block>
              );
            })}
          </Track>
        ))}

        <div
          className="pointer-events-none absolute inset-y-0 w-px bg-white"
          style={{ left: time * perSecond }}
        >
          <span className="absolute -top-0 -left-[5px] size-[11px] rounded-full bg-white shadow" />
        </div>
      </div>
    </div>
  );
}

function Track({ label, children }: { label?: string; children: ReactNode }) {
  return (
    <div className="relative mt-1.5 h-8 rounded-md bg-secondary/30 has-[[data-tall]]:h-12">
      {label && (
        <span className="absolute inset-0 grid place-items-center text-[11px] text-muted-foreground">
          {label}
        </span>
      )}
      {children}
    </div>
  );
}

function Block({
  left,
  width,
  selected,
  color,
  tall,
  fixed,
  onGrip,
  onFocus,
  children,
}: {
  left: number;
  width: number;
  selected: boolean;
  color: string;
  tall?: boolean;
  /** Can be moved but not made longer or shorter. */
  fixed?: boolean;
  onGrip: (grip: Grip) => (event: ReactPointerEvent) => void;
  onFocus: () => void;
  children: ReactNode;
}) {
  return (
    <div
      role="button"
      tabIndex={0}
      data-tall={tall || undefined}
      onFocus={onFocus}
      onPointerDown={onGrip("move")}
      className={cn(
        "absolute inset-y-0 flex cursor-grab items-center justify-center overflow-hidden rounded-md px-2.5 text-[10px] font-medium whitespace-nowrap outline-none",
        color,
        selected ? "z-10 ring-2 ring-white" : "ring-1 ring-black/40",
      )}
      style={{ left, width: Math.max(4, width - 1) }}
    >
      {children}
      {!fixed && (
        <>
          <span
            onPointerDown={onGrip("start")}
            className="absolute inset-y-0 left-0 w-2 cursor-ew-resize hover:bg-white/30"
          />
          <span
            onPointerDown={onGrip("end")}
            className="absolute inset-y-0 right-0 w-2 cursor-ew-resize hover:bg-white/30"
          />
        </>
      )}
    </div>
  );
}

/** Loudness is measured every 50 ms. */
const LEVELS_PER_SECOND = 20;

function Wave({ levels, start, end }: { levels: number[]; start: number; end: number }) {
  const path = useMemo(() => {
    const part = levels.slice(
      Math.floor(start * LEVELS_PER_SECOND),
      Math.ceil(end * LEVELS_PER_SECOND),
    );
    if (part.length < 2) return "";
    const step = Math.max(1, Math.floor(part.length / 600));
    const points: string[] = [];
    for (let i = 0; i < part.length; i += step) {
      const peak = Math.max(...part.slice(i, i + step));
      const height = Math.min(1, Math.sqrt(peak) * 1.6) * 46;
      points.push(`M${(i / part.length) * 1000} ${50 - height}V${50 + height}`);
    }
    return points.join("");
  }, [levels, start, end]);
  if (!path) return null;
  return (
    <svg
      viewBox="0 0 1000 100"
      preserveAspectRatio="none"
      className="pointer-events-none absolute inset-0 size-full text-[#a99bff]/45"
    >
      <path d={path} stroke="currentColor" vectorEffect="non-scaling-stroke" />
    </svg>
  );
}
