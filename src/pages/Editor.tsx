import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  FolderOpen,
  ImageDown,
  Pause,
  Play,
  Redo2,
  ScanText,
  Scissors,
  Trash2,
  Undo2,
  Upload,
  Video,
  ZoomIn,
} from "lucide-react";
import { toast } from "sonner";

import { ExportDialog } from "@/components/editor/ExportDialog";
import { Inspector } from "@/components/editor/Inspector";
import { Stage } from "@/components/editor/Stage";
import { TextDialog } from "@/components/editor/TextDialog";
import { Timeline } from "@/components/editor/Timeline";
import type { Selection } from "@/components/editor/Timeline";
import { AppShell } from "@/components/Layout/AppShell";
import { Button } from "@/components/ui/button";
import { Toaster } from "@/components/ui/sonner";
import { useEditor } from "@/hooks/useEditor";
import { usePlayer } from "@/hooks/usePlayer";
import {
  isMac,
  newRecording,
  openProjectsWindow,
  savePicture,
  showInFolder,
  waveform,
} from "@/lib/tauri";
import { clock, splitAt, toSource } from "@/lib/time";
import type { Edit, Rect, Zoom } from "@/types/app";

const COMMAND = isMac ? "⌘" : "Ctrl+";
const NO_CROP: [number, number, number, number] = [0, 0, 1, 1];

/** The whole recording with nothing around it, for choosing a crop. */
function uncropped(edit: Edit): Edit {
  return {
    ...edit,
    zoom: { ...edit.zoom, enabled: false },
    scenes: [],
    clips: edit.clips.map((clip) => ({ ...clip, transition: "cut" })),
    frame: { ...edit.frame, crop: null, aspect: "source", background: "none" },
    camera: { ...edit.camera, visible: false },
  };
}

function isTyping(target: EventTarget | null) {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable ||
      target.matches("textarea, select, input:not([type=range]):not([type=color])"))
  );
}

export default function Editor({ sessionId }: { sessionId: string }) {
  const editor = useEditor(sessionId);
  const { project, edit, result, change, setTrial } = editor;
  const canvas = useRef<HTMLCanvasElement>(null);
  const duration = result?.duration ?? project?.duration ?? 0;
  const player = usePlayer(sessionId, canvas, duration, editor.revision, project?.hasSound || !!edit?.audio.music || !!edit?.voiceover.some((line) => line.file) || !!edit?.cursor.clickSound || !!edit?.cursor.keySound);

  const [picked, setSelection] = useState<Selection>(null);
  const [scale, setScale] = useState(1);
  const [levels, setLevels] = useState<number[]>([]);
  const [exporting, setExporting] = useState(false);
  const [reading, setReading] = useState(false);
  const [picking, setPicking] = useState(false);
  const [cropping, setCropping] = useState<Rect | null>(null);

  useEffect(() => {
    if (project?.hasSound) waveform(project.id).then(setLevels).catch(console.error);
  }, [project]);

  const zooms = useMemo(
    () =>
      !edit?.zoom.enabled ? [] : edit.zoom.auto ? (result?.zooms ?? []) : edit.zoom.items,
    [edit, result],
  );

  // Undo can take the selected item away.
  const selection = useMemo(() => {
    if (!picked || !edit) return null;
    const list = {
      clip: edit.clips,
      zoom: zooms,
      scene: edit.scenes,
      overlay: edit.overlays,
      cue: edit.captions.cues,
      line: edit.voiceover,
    }[picked.kind];
    return picked.index < list.length ? picked : null;
  }, [picked, edit, zooms]);

  /** Edit the zooms, taking over from the automatic plan if needed. */
  const changeZooms = useCallback(
    (update: (items: Zoom[]) => void) =>
      change((d) => {
        if (d.zoom.auto) d.zoom.items = structuredClone(zooms);
        d.zoom.auto = false;
        d.zoom.enabled = true;
        update(d.zoom.items);
      }),
    [change, zooms],
  );

  const sourceTime = edit ? toSource(edit.clips, player.time) : 0;

  const remove = useCallback(() => {
    if (!selection) return;
    const { kind, index } = selection;
    if (kind === "zoom") changeZooms((items) => void items.splice(index, 1));
    else
      change((d) => {
        if (kind === "overlay") d.overlays.splice(index, 1);
        if (kind === "scene") d.scenes.splice(index, 1);
        if (kind === "cue") d.captions.cues.splice(index, 1);
        if (kind === "line") d.voiceover.splice(index, 1);
        // Something has to be left to play.
        if (kind === "clip" && d.clips.length > 1) d.clips.splice(index, 1);
      });
    setSelection(null);
  }, [selection, change, changeZooms]);

  const split = useCallback(() => {
    change((d) => void (d.clips = splitAt(d.clips, player.time)));
    setSelection(null);
  }, [change, player.time]);

  const addZoom = useCallback(() => {
    if (!project) return;
    const start = Math.min(sourceTime, Math.max(0, project.duration - 0.6));
    const next = zooms.find((z) => z.start > start)?.start ?? project.duration;
    if (zooms.some((z) => start >= z.start && start < z.end) || next - start < 0.5) {
      toast("There is already a zoom here.");
      return;
    }
    const zoom: Zoom = {
      start,
      end: Math.min(start + 3, next),
      level: 1.8,
      follow: project.hasPointer,
      x: 0.5,
      y: 0.5,
      instant: false,
      calm: 0.24,
    };
    changeZooms((items) => {
      items.push(zoom);
      items.sort((a, b) => a.start - b.start);
    });
    setSelection({ kind: "zoom", index: zooms.filter((z) => z.start < start).length });
  }, [project, sourceTime, zooms, changeZooms]);

  const closeCrop = useCallback(
    (save: boolean) => {
      if (save && cropping) {
        const { x, y, width, height } = cropping;
        const whole = width > 0.995 && height > 0.995;
        change((d) => void (d.frame.crop = whole ? null : [x, y, width, height]));
      }
      setCropping(null);
      setTrial(null);
    },
    [cropping, change, setTrial],
  );

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (exporting || reading || isTyping(event.target)) return;
      const key = event.key.toLowerCase();
      const command = event.metaKey || event.ctrlKey;
      const run = (action: () => void) => {
        event.preventDefault();
        action();
      };
      if (key === "escape") {
        setPicking(false);
        if (cropping) closeCrop(false);
      }
      if (command && key === "z") run(event.shiftKey ? editor.redo : editor.undo);
      else if (command && key === "y") run(editor.redo);
      else if (command && key === "e") run(() => setExporting(true));
      else if (command || event.altKey || cropping) return;
      else if (key === " ") {
        // Space on a focused button presses it; anywhere else it plays.
        if (!(event.target instanceof HTMLButtonElement)) run(player.toggle);
      } else if (key === "s") run(split);
      else if (key === "z") run(addZoom);
      else if (key === "delete" || key === "backspace") run(remove);
      else if (
        (key === "arrowleft" || key === "arrowright") &&
        !(event.target instanceof HTMLInputElement)
      ) {
        const amount = event.shiftKey ? 1 : 1 / 30;
        run(() => player.seek(player.time + (key === "arrowleft" ? -amount : amount)));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const report = (error: unknown) => toast.error(String(error));
  const go = (action: () => Promise<void>) => () => {
    player.pause();
    action().catch(report);
  };

  if (editor.error || !project || !edit) {
    return (
      <AppShell label="Editor" actions={<span />}>
        <div className="grid flex-1 place-items-center text-[13px] text-muted-foreground">
          {editor.error ? (
            <div className="flex max-w-md flex-col items-center gap-3 text-center">
              <p>This recording could not be opened: {editor.error}</p>
              <Button variant="outline" onClick={() => void openProjectsWindow().catch(report)}>
                See all projects
              </Button>
            </div>
          ) : (
            "Opening…"
          )}
        </div>
        <Toaster />
      </AppShell>
    );
  }

  // Overlays are stored on the recorded frame; the stage works on the canvas.
  const crop = edit.frame.crop ?? NO_CROP;
  const { screen } = player;
  const overlay = selection?.kind === "overlay" ? edit.overlays[selection.index] : undefined;
  const shown = overlay && sourceTime >= overlay.start && sourceTime <= overlay.end;
  const box = cropping
    ? { ...cropping, crop: true }
    : shown && screen && !player.playing
      ? {
          x: screen.x + ((overlay.x - crop[0]) / crop[2]) * screen.width,
          y: screen.y + ((overlay.y - crop[1]) / crop[3]) * screen.height,
          width: (overlay.width / crop[2]) * screen.width,
          height: (overlay.height / crop[3]) * screen.height,
          directional: overlay.kind === "arrow",
        }
      : null;
  const toFrame = (x: number, y: number) =>
    screen && {
      x: crop[0] + ((x - screen.x) / screen.width) * crop[2],
      y: crop[1] + ((y - screen.y) / screen.height) * crop[3],
    };
  const moveBox = (next: Rect) => {
    if (cropping) return setCropping(next);
    const from = toFrame(next.x, next.y);
    if (!screen || !from || selection?.kind !== "overlay") return;
    change((d) =>
      void Object.assign(d.overlays[selection.index], from, {
        width: (next.width / screen.width) * crop[2],
        height: (next.height / screen.height) * crop[3],
      }),
    );
  };
  const pickFocus = (x: number, y: number) => {
    const point = toFrame(x, y);
    setPicking(false);
    if (!point || selection?.kind !== "zoom") return;
    const limit = (v: number) => Math.min(1, Math.max(0, v));
    changeZooms((items) =>
      void Object.assign(items[selection.index], {
        x: limit(point.x),
        y: limit(point.y),
        follow: false,
      }),
    );
  };

  const still = async () => {
    try {
      const path = await savePicture(project.id, edit, player.time, project.defaultFolder);
      toast.success("Picture saved", {
        action: { label: "Show", onClick: () => void showInFolder(path).catch(report) },
      });
    } catch (error) {
      report(error);
    }
  };

  const name = edit.name || project.name;
  return (
    <AppShell
      label={
        <input
          key={name}
          defaultValue={name}
          aria-label="Project name"
          maxLength={120}
          className="w-72 rounded-md bg-transparent px-1.5 py-1 text-foreground outline-none hover:bg-secondary focus:bg-secondary"
          onKeyDown={(event) => event.key === "Enter" && event.currentTarget.blur()}
          onBlur={(event) => {
            const next = event.target.value.trim();
            if (next && next !== name) change((d) => void (d.name = next));
            else event.target.value = name;
          }}
        />
      }
      actions={
        <>
          <Button variant="ghost" size="sm" onClick={go(openProjectsWindow)}>
            <FolderOpen /> Projects
          </Button>
          <Button variant="ghost" size="sm" onClick={go(newRecording)}>
            <Video /> New recording
          </Button>
          <Button
            size="sm"
            className="bg-[#7C3AED] text-white hover:bg-[#6D28D9]"
            title={`${COMMAND}E`}
            onClick={() => {
              player.pause();
              if (cropping) closeCrop(false);
              setExporting(true);
            }}
          >
            <Upload /> Export
          </Button>
        </>
      }
    >
      <div className="flex min-h-0 flex-1">
        <div className="flex min-w-0 flex-1 flex-col">
          <div className="flex min-h-0 flex-1 flex-col bg-[#0c0c0f] p-5">
            {player.error && (
              <p role="alert" className="mb-2 text-center text-[12px] text-red-400">
                The preview could not be drawn: {player.error}
              </p>
            )}
            <Stage
              canvas={canvas}
              width={result?.width ?? project.width}
              height={result?.height ?? project.height}
              box={box}
              onBox={moveBox}
              camera={project.hasCamera && edit.camera.visible && !cropping && !overlay ? edit.camera : null}
              onCamera={(x, y) => change((d) => void Object.assign(d.camera, { x, y }))}
              onPick={picking && selection?.kind === "zoom" ? pickFocus : null}
            />
          </div>

          {cropping ? (
            <div className="flex h-12 shrink-0 items-center justify-center gap-2 border-t border-border text-[12px]">
              <span className="mr-2 text-muted-foreground">Drag the box to choose what to keep</span>
              <Button variant="ghost" size="sm" onClick={() => closeCrop(false)}>Cancel</Button>
              <Button size="sm" onClick={() => closeCrop(true)}>Keep this part</Button>
            </div>
          ) : (
            <div className="flex h-12 shrink-0 items-center gap-1 border-t border-border px-4">
              <Button variant="ghost" size="icon" title={`Undo (${COMMAND}Z)`} aria-label="Undo" disabled={!editor.canUndo} onClick={editor.undo}>
                <Undo2 />
              </Button>
              <Button variant="ghost" size="icon" title={`Redo (${COMMAND}Shift+Z)`} aria-label="Redo" disabled={!editor.canRedo} onClick={editor.redo}>
                <Redo2 />
              </Button>
              <Button variant="ghost" size="sm" title="Split at the playhead (S)" onClick={split}>
                <Scissors /> Split
              </Button>
              <Button variant="ghost" size="sm" title="Add a zoom at the playhead (Z)" onClick={addZoom}>
                <ZoomIn /> Zoom
              </Button>
              <Button variant="ghost" size="icon" title="Delete the selection (Delete)" aria-label="Delete the selection" disabled={!selection} onClick={remove}>
                <Trash2 />
              </Button>
              <div className="flex flex-1 items-center justify-center gap-3">
                <span className="w-14 text-right text-[12px] tabular-nums">{clock(player.time, true)}</span>
                <Button size="icon-lg" className="rounded-full" title="Play or pause (Space)" aria-label={player.playing ? "Pause" : "Play"} onClick={player.toggle}>
                  {player.playing ? <Pause className="fill-current" /> : <Play className="fill-current" />}
                </Button>
                <span className="w-14 text-[12px] tabular-nums text-muted-foreground">{clock(duration, true)}</span>
              </div>
              <Button
                variant="ghost"
                size="icon"
                title="Copy the text in this picture"
                aria-label="Copy the text in this picture"
                onClick={() => {
                  player.pause();
                  setReading(true);
                }}
              >
                <ScanText />
              </Button>
              <Button variant="ghost" size="icon" title="Save this frame as a picture" aria-label="Save this frame as a picture" onClick={() => void still()}>
                <ImageDown />
              </Button>
              <input
                type="range"
                aria-label="Timeline zoom"
                title="Timeline zoom"
                className="w-28 accent-[#8B5CF6]"
                min={1}
                max={20}
                step={0.5}
                value={scale}
                onChange={(event) => setScale(Number(event.target.value))}
              />
            </div>
          )}

          <div className="shrink-0 border-t border-border">
            <Timeline
              project={project}
              edit={edit}
              zooms={zooms}
              levels={levels}
              duration={duration}
              time={player.time}
              scale={scale}
              selection={selection}
              onSelect={(next) => {
                setPicking(false);
                setSelection(next);
              }}
              onSeek={player.seek}
              onRange={(kind, index, start, end) => {
                if (kind === "zoom") {
                  // Zooms may touch but not overlap.
                  const low = zooms[index - 1]?.end ?? 0;
                  const high = zooms[index + 1]?.start ?? project.duration;
                  const range = { start: Math.max(low, start), end: Math.min(high, end) };
                  if (range.end - range.start < 0.3) return;
                  changeZooms((items) => void Object.assign(items[index], range));
                } else if (kind === "scene") {
                  const low = edit.scenes[index - 1]?.end ?? 0;
                  const high = edit.scenes[index + 1]?.start ?? project.duration;
                  const range = { start: Math.max(low, start), end: Math.min(high, end) };
                  if (range.end - range.start < 0.3) return;
                  change((d) => void Object.assign(d.scenes[index], range));
                } else {
                  change((d) => {
                    const list = kind === "overlay" ? d.overlays : d.captions.cues;
                    Object.assign(list[index], { start, end });
                  });
                }
              }}
              onLine={(index, start) => change((d) => void (d.voiceover[index].start = start))}
              onTrim={(index, grip, source) =>
                change((d) => {
                  const clip = d.clips[index];
                  // Stay clear of the neighbours, or a moment would play twice.
                  const low = d.clips[index - 1]?.end ?? 0;
                  const high = d.clips[index + 1]?.start ?? project.duration;
                  if (grip === "start") {
                    clip.start = Math.max(low, Math.min(source, clip.end - 0.1));
                  } else {
                    clip.end = Math.min(high, Math.max(source, clip.start + 0.1));
                  }
                })
              }
            />
          </div>
        </div>

        <Inspector
          project={project}
          edit={edit}
          zooms={zooms}
          sourceTime={sourceTime}
          change={change}
          changeZooms={changeZooms}
          selection={selection}
          onSelect={setSelection}
          onReveal={(seconds) => player.seek(player.time + seconds)}
          onRemove={remove}
          onCrop={() => {
            player.pause();
            const [x, y, width, height] = crop;
            setCropping({ x, y, width, height });
            setTrial(uncropped(edit));
          }}
          picking={picking}
          onPickFocus={() => {
            player.pause();
            setPicking(!picking);
          }}
        />
      </div>
      {reading && (
        <TextDialog id={project.id} edit={edit} time={player.time} onClose={() => setReading(false)} />
      )}
      {exporting && (
        <ExportDialog project={project} edit={edit} name={name} onClose={() => setExporting(false)} />
      )}
      <Toaster />
    </AppShell>
  );
}
