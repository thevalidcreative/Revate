import { useCallback, useEffect, useRef, useState } from "react";
import type { RefObject } from "react";

import { assetUrl, previewFrame, previewSound } from "@/lib/tauri";
import type { Rect } from "@/types/app";

const HEADER = 24;
const SOUND_DELAY_MS = 350;

/** Fetched whole, because Linux cannot play media straight from `asset:`. */
async function loadSound(path: string): Promise<HTMLAudioElement> {
  const reply = await fetch(assetUrl(path));
  if (!reply.ok) throw new Error(`the sound could not be read (${reply.status})`);
  return new Audio(URL.createObjectURL(await reply.blob()));
}

function release(sound: HTMLAudioElement | null) {
  if (!sound) return;
  sound.pause();
  URL.revokeObjectURL(sound.src);
}

/**
 * Plays the finished video on a canvas.
 *
 * Frames are drawn by the same Rust code as the export. The next one is asked
 * for only when the last has arrived, so a slow computer shows fewer frames
 * instead of falling behind the sound, which is the clock.
 */
export function usePlayer(
  id: string,
  canvas: RefObject<HTMLCanvasElement | null>,
  duration: number,
  revision: number,
  hasSound: boolean,
) {
  const [time, setTime] = useState(0);
  const [playing, setPlaying] = useState(false);
  /** Where the recording sits on the canvas, as fractions of it. */
  const [screen, setScreen] = useState<Rect | null>(null);
  const [error, setError] = useState<string | null>(null);

  const position = useRef(0);
  const running = useRef(false);
  const started = useRef({ at: 0, from: 0 });
  const audio = useRef<HTMLAudioElement | null>(null);
  const busy = useRef(false);
  const dirty = useRef(false);

  const draw = useCallback(async () => {
    if (busy.current) {
      dirty.current = true;
      return;
    }
    busy.current = true;
    do {
      dirty.current = false;
      try {
        const buffer = await previewFrame(id, position.current);
        const view = new DataView(buffer);
        const width = view.getUint32(0, true);
        const height = view.getUint32(4, true);
        const target = canvas.current;
        const context = target?.getContext("2d");
        if (target && context) {
          if (target.width !== width || target.height !== height) {
            target.width = width;
            target.height = height;
          }
          const pixels = new Uint8ClampedArray(buffer, HEADER);
          context.putImageData(new ImageData(pixels, width, height), 0, 0);
        }
        const [x, y, w, h] = [8, 12, 16, 20].map((i) => view.getFloat32(i, true));
        setScreen({
          x: x / width,
          y: y / height,
          width: w / width,
          height: h / height,
        });
        setError(null);
      } catch (reason) {
        setError(String(reason));
        break;
      }
    } while (dirty.current);
    busy.current = false;
  }, [canvas, id]);

  const pause = useCallback(() => {
    running.current = false;
    audio.current?.pause();
    setPlaying(false);
  }, []);

  const seek = useCallback(
    (to: number) => {
      const at = Math.min(Math.max(0, to), duration);
      position.current = at;
      started.current = { at: performance.now(), from: at };
      if (audio.current) audio.current.currentTime = at;
      setTime(at);
      if (!running.current) void draw();
    },
    [draw, duration],
  );

  const play = useCallback(() => {
    if (duration <= 0) return;
    if (position.current >= duration - 0.05) seek(0);
    running.current = true;
    started.current = { at: performance.now(), from: position.current };
    setPlaying(true);
    if (audio.current) {
      audio.current.currentTime = position.current;
      // Without sound the wall clock takes over.
      audio.current.play().catch(() => {});
    }
  }, [duration, seek]);

  // The playback loop.
  useEffect(() => {
    if (!playing) return;
    let frame = 0;
    const tick = () => {
      if (!running.current) return;
      const sound = audio.current;
      const audible = sound && !sound.paused && !sound.ended && sound.readyState >= 3;
      const next = audible
        ? sound.currentTime
        : started.current.from + (performance.now() - started.current.at) / 1000;
      if (audible) started.current = { at: performance.now(), from: next };
      position.current = Math.min(next, duration);
      setTime(position.current);
      if (!busy.current) void draw();
      if (next >= duration) pause();
      else frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [playing, duration, draw, pause]);

  // Redraw after every applied edit, and stay inside a shortened video.
  useEffect(() => {
    if (revision === 0) return;
    if (position.current > duration) seek(duration);
    else void draw();
  }, [revision, duration, draw, seek]);

  // Mix the sound again once edits settle.
  useEffect(() => {
    if (revision === 0) return;
    let live = true;
    const timer = window.setTimeout(async () => {
      try {
        const path = hasSound ? await previewSound(id) : null;
        const next = path ? await loadSound(path) : null;
        if (!live) return release(next);
        release(audio.current);
        audio.current = next;
        if (audio.current && running.current) {
          audio.current.currentTime = position.current;
          audio.current.play().catch(() => {});
        }
      } catch (reason) {
        console.error("sound preview failed", reason);
      }
    }, SOUND_DELAY_MS);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [id, revision, hasSound]);

  useEffect(
    () => () => {
      running.current = false;
      release(audio.current);
      audio.current = null;
    },
    [],
  );

  const toggle = useCallback(
    () => (running.current ? pause() : play()),
    [pause, play],
  );
  return { time, playing, screen, error, seek, toggle, pause };
}
