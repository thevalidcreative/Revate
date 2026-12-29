import { useEffect, useRef } from "react";

import { INKS, savedInk, saveInk } from "@/lib/ink";
import { toggleDrawing, useAppEvent } from "@/lib/tauri";

type Point = { x: number; y: number };
type Shape = "line" | "arrow" | "box";
type Stroke = { shape: Shape; ink: string; points: Point[] };

/** Everything fades this long after the last stroke, in ms. */
const STAY = 4000;
const FADE = 500;
const WIDTH = 5;

function trace(c: CanvasRenderingContext2D, { shape, points }: Stroke) {
  const [first, last] = [points[0], points[points.length - 1]];
  c.beginPath();
  if (shape === "box") {
    c.roundRect(Math.min(first.x, last.x), Math.min(first.y, last.y), Math.abs(last.x - first.x), Math.abs(last.y - first.y), 8);
    return;
  }
  c.moveTo(first.x, first.y);
  if (shape === "arrow") {
    const angle = Math.atan2(last.y - first.y, last.x - first.x);
    const head = Math.min(26, Math.hypot(last.x - first.x, last.y - first.y) / 2);
    c.lineTo(last.x, last.y);
    for (const side of [-0.5, 0.5]) {
      c.moveTo(last.x, last.y);
      c.lineTo(last.x - head * Math.cos(angle + side), last.y - head * Math.sin(angle + side));
    }
    return;
  }
  // Curves through the middles, so a quick stroke has no corners.
  for (let i = 1; i < points.length - 1; i++) {
    const [a, b] = [points[i], points[i + 1]];
    c.quadraticCurveTo(a.x, a.y, (a.x + b.x) / 2, (a.y + b.y) / 2);
  }
  c.lineTo(last.x, last.y);
}

/** Lies over the recorded area, so what is drawn here is in the video. */
export default function Drawing() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const state = useRef({ strokes: [] as Stroke[], drawing: false, ink: savedInk(), idleSince: 0 });

  const paint = useRef(() => {});
  useEffect(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    const element = canvas.current!;
    const c = element.getContext("2d")!;
    let frame = 0;
    let timer = 0;
    const draw = () => {
      frame = 0;
      const s = state.current;
      const age = s.drawing ? 0 : performance.now() - s.idleSince;
      if (age >= STAY + FADE) s.strokes = [];
      const ratio = window.devicePixelRatio;
      const [w, h] = [Math.round(window.innerWidth * ratio), Math.round(window.innerHeight * ratio)];
      if (element.width !== w || element.height !== h) [element.width, element.height] = [w, h];
      c.setTransform(ratio, 0, 0, ratio, 0, 0);
      c.clearRect(0, 0, w, h);
      c.lineCap = c.lineJoin = "round";
      c.globalAlpha = Math.min(1, Math.max(0, 1 - (age - STAY) / FADE));
      for (const stroke of s.strokes) {
        trace(c, stroke);
        // A dark edge keeps every colour readable on any page.
        c.strokeStyle = "rgba(0,0,0,0.35)";
        c.lineWidth = WIDTH + 2;
        c.stroke();
        c.strokeStyle = stroke.ink;
        c.lineWidth = WIDTH;
        c.stroke();
      }
      window.clearTimeout(timer);
      if (s.strokes.length === 0 || s.drawing) return;
      if (age < STAY) timer = window.setTimeout(paint.current, STAY - age);
      else paint.current();
    };
    paint.current = () => {
      if (!frame) frame = requestAnimationFrame(draw);
    };
    const onKey = (event: KeyboardEvent) => {
      const s = state.current;
      if (event.key === "Escape") void toggleDrawing().catch(console.error);
      if (event.key === "Backspace" || event.key.toLowerCase() === "z") s.strokes.pop();
      const ink = INKS[Number(event.key) - 1];
      if (ink && !event.shiftKey) {
        s.ink = ink;
        saveInk(ink);
      }
      paint.current();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("resize", paint.current);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("resize", paint.current);
      window.clearTimeout(timer);
      cancelAnimationFrame(frame);
    };
  }, []);
  useAppEvent<string>("ink", (ink) => void (state.current.ink = ink));

  const finish = () => {
    const s = state.current;
    if (!s.drawing) return;
    s.drawing = false;
    s.idleSince = performance.now();
    paint.current();
  };

  return (
    <canvas
      ref={canvas}
      className="fixed inset-0 size-full cursor-crosshair touch-none"
      // macOS passes clicks on a fully transparent window to what is below.
      style={{ background: "rgba(0,0,0,0.012)" }}
      onContextMenu={(event) => event.preventDefault()}
      onPointerDown={(event) => {
        if (event.button !== 0) return;
        event.currentTarget.setPointerCapture(event.pointerId);
        const at = { x: event.clientX, y: event.clientY };
        const shape = event.shiftKey ? "arrow" : event.ctrlKey || event.metaKey ? "box" : "line";
        const s = state.current;
        s.drawing = true;
        s.strokes.push({ shape, ink: s.ink, points: [at, at] });
        paint.current();
      }}
      onPointerMove={(event) => {
        const s = state.current;
        const stroke = s.strokes[s.strokes.length - 1];
        if (!s.drawing || !stroke) return;
        const at = { x: event.clientX, y: event.clientY };
        if (stroke.shape === "line") stroke.points.push(at);
        else stroke.points[1] = at;
        paint.current();
      }}
      onPointerUp={finish}
      onPointerCancel={finish}
    />
  );
}
