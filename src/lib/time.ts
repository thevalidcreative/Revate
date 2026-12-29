import type { Clip, Line } from "@/types/app";

/** `1:05` or, with tenths, `1:05.3`. */
export function clock(seconds: number, tenths = false): string {
  const total = Math.max(0, seconds);
  const minutes = Math.floor(total / 60);
  const rest = Math.floor(total % 60);
  const text = `${minutes}:${String(rest).padStart(2, "0")}`;
  return tenths ? `${text}.${Math.floor((total % 1) * 10)}` : text;
}

export const clipLength = (clip: Clip) => (clip.end - clip.start) / clip.speed;

export const totalLength = (clips: Clip[]) =>
  clips.reduce((sum, clip) => sum + clipLength(clip), 0);

/** Recording time shown at an output time. Mirrors `timeline.rs`. */
export function toSource(clips: Clip[], time: number): number {
  let at = 0;
  for (const clip of clips) {
    const length = clipLength(clip);
    if (time < at + length) return clip.start + (time - at) * clip.speed;
    at += length;
  }
  return clips.at(-1)?.end ?? 0;
}

/** Output ranges where a recording range is visible. */
export function toOutput(
  clips: Clip[],
  start: number,
  end: number,
): [number, number][] {
  const out: [number, number][] = [];
  let at = 0;
  for (const clip of clips) {
    const from = Math.max(start, clip.start);
    const to = Math.min(end, clip.end);
    if (to >= from) {
      const a = at + (from - clip.start) / clip.speed;
      const b = at + (to - clip.start) / clip.speed;
      const last = out.at(-1);
      if (last && a - last[1] < 1e-6) last[1] = b;
      else out.push([a, b]);
    }
    at += clipLength(clip);
  }
  return out;
}

/** When a line of the voiceover starts in the video. Mirrors `timeline.rs`. */
export const lineStart = (clips: Clip[], line: Line): number | undefined =>
  toOutput(clips, line.start, line.start + Math.max(line.length, 0.1))[0]?.[0];

/** How long a line takes, guessed from its words until it has been spoken. */
export const lineLength = (line: Line) =>
  line.file ? line.length : Math.max(0.8, line.text.length / 15 / line.speed);

/** Cut the clip under an output time in two. */
export function splitAt(clips: Clip[], time: number): Clip[] {
  const source = toSource(clips, time);
  return clips.flatMap((clip) =>
    source > clip.start + 0.05 && source < clip.end - 0.05
      ? [
          { ...clip, end: source },
          { ...clip, start: source, transition: "cut" },
        ]
      : [clip],
  );
}

/** Take a stretch of the recording out of the video. */
export function cutRange(clips: Clip[], start: number, end: number): Clip[] {
  const least = 0.05;
  const kept = clips.flatMap((clip) => {
    if (end <= clip.start || start >= clip.end) return [clip];
    return [
      { ...clip, end: Math.min(clip.end, start) },
      { ...clip, start: Math.max(clip.start, end), transition: "cut" },
    ].filter((part) => part.end - part.start > least);
  });
  // Something has to be left to play.
  return kept.length > 0 ? kept : clips;
}
