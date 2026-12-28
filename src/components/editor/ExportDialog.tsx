import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { Check, FolderOpen, Loader2, X } from "lucide-react";
import { toast } from "sonner";

import { Choice, fieldClass } from "@/components/editor/controls";
import { Button } from "@/components/ui/button";
import {
  cancelExport,
  exportVideo,
  saveCaptions,
  saveDemo,
  saveGuide,
  saveScroll,
  showInFolder,
  useAppEvent,
} from "@/lib/tauri";
import { clock } from "@/lib/time";
import { cn } from "@/lib/utils";
import type { Edit, ExportSettings, ProjectData } from "@/types/app";

type Output = "video" | "vertical" | "square" | "gif" | "guide" | "demo" | "page" | "captions";

const OUTPUTS: { id: Output; label: string; hint: string }[] = [
  { id: "video", label: "Video", hint: "Exactly as in the preview" },
  { id: "vertical", label: "Vertical video", hint: "9:16, follows the cursor" },
  { id: "square", label: "Square video", hint: "1:1, follows the cursor" },
  { id: "gif", label: "GIF", hint: "Small and silent, for docs and chat" },
  { id: "guide", label: "Step-by-step guide", hint: "A web page with a picture per click" },
  { id: "demo", label: "Clickable demo", hint: "A web page people click through themselves" },
  { id: "page", label: "Scrolling screenshot", hint: "One tall picture of a page you scroll through" },
  { id: "captions", label: "Caption file", hint: "SRT, for YouTube and others" },
];

const NEEDS_CLICKS: Output[] = ["guide", "demo"];

/** The same edit in another shape, following the action. */
function reshaped(edit: Edit, aspect: string): Edit {
  return { ...edit, frame: { ...edit.frame, aspect, fill: true } };
}

export function ExportDialog({
  project,
  edit,
  name,
  onClose,
}: {
  project: ProjectData;
  edit: Edit;
  name: string;
  onClose: () => void;
}) {
  const [wanted, setWanted] = useState<Output[]>(["video"]);
  const [format, setFormat] = useState<ExportSettings["format"]>("mp4");
  const [resolution, setResolution] = useState(1080);
  const [fps, setFps] = useState(60);
  const [quality, setQuality] = useState<ExportSettings["quality"]>("balanced");
  const [folder, setFolder] = useState(project.defaultFolder);

  const [current, setCurrent] = useState<Output | null>(null);
  const [progress, setProgress] = useState({ value: 0, secondsLeft: 0 });
  const [saved, setSaved] = useState<{ id: Output; path: string }[]>([]);
  useAppEvent<typeof progress>("export-progress", setProgress);

  const hasCaptions = edit.captions.cues.length > 0;
  const unavailable = (id: Output) =>
    (id === "captions" && !hasCaptions) ||
    (NEEDS_CLICKS.includes(id) && project.clicks.length === 0);

  const make = async (id: Output): Promise<string> => {
    const settings: ExportSettings = {
      format,
      resolution: resolution || null,
      fps,
      quality,
    };
    const video = async (shape: Edit, suffix: string, how = settings) =>
      (await exportVideo(project.id, shape, how, folder, name + suffix)).path;
    switch (id) {
      case "video":
        return video(edit, "");
      case "vertical":
        return video(reshaped(edit, "9:16"), " vertical");
      case "square":
        return video(reshaped(edit, "1:1"), " square");
      case "gif":
        return video(edit, "", { format: "gif", resolution: 540, fps: 15, quality });
      case "guide":
        return saveGuide(project.id, edit, folder);
      case "demo":
        return saveDemo(project.id, edit, folder);
      case "page":
        return saveScroll(project.id, edit, folder);
      case "captions":
        return saveCaptions(project.id, edit, folder);
    }
  };

  const start = async () => {
    setSaved([]);
    // One after the other: each already uses the whole processor.
    for (const { id } of OUTPUTS) {
      if (!wanted.includes(id) || unavailable(id)) continue;
      setProgress({ value: 0, secondsLeft: 0 });
      setCurrent(id);
      try {
        const path = await make(id);
        setSaved((old) => [...old, { id, path }]);
      } catch (error) {
        if (!String(error).includes("cancelled")) toast.error(String(error));
        break;
      }
    }
    setCurrent(null);
  };

  const pickFolder = async () => {
    const path = await open({ directory: true, defaultPath: folder });
    if (typeof path === "string") setFolder(path);
  };

  const busy = current !== null;
  const videos = wanted.some((id) => ["video", "vertical", "square"].includes(id));
  const label = (id: Output) => OUTPUTS.find((o) => o.id === id)?.label;

  return (
    <div
      // Takes the focus when its background is clicked, so Escape keeps working.
      tabIndex={-1}
      className="fixed inset-0 z-40 grid place-items-center bg-black/60 p-6 outline-none"
      onKeyDown={(event) => {
        event.stopPropagation();
        if (event.key === "Escape" && !busy) onClose();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Export"
        className="flex max-h-full w-full max-w-[520px] flex-col gap-4 overflow-y-auto rounded-2xl border border-border bg-card p-5"
      >
        <div className="flex items-center justify-between">
          <h2 className="text-[15px] font-semibold">Export</h2>
          <Button autoFocus variant="ghost" size="icon-sm" aria-label="Close" disabled={busy} onClick={onClose}>
            <X />
          </Button>
        </div>

        <fieldset disabled={busy} className="grid grid-cols-2 gap-2">
          <legend className="mb-2 text-[12px] text-muted-foreground">
            Make any of these from this one recording
          </legend>
          {OUTPUTS.map(({ id, label, hint }) => {
            const on = wanted.includes(id) && !unavailable(id);
            return (
              <button
                key={id}
                type="button"
                role="checkbox"
                aria-checked={on}
                disabled={unavailable(id)}
                onClick={() =>
                  setWanted((old) => (on ? old.filter((o) => o !== id) : [...old, id]))
                }
                className={cn(
                  "flex items-start gap-2.5 rounded-lg border p-2.5 text-left transition-colors focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none disabled:opacity-40",
                  on ? "border-[#8B5CF6] bg-[#8B5CF6]/10" : "border-border hover:bg-secondary/50",
                )}
              >
                <span
                  className={cn(
                    "mt-0.5 grid size-4 shrink-0 place-items-center rounded border",
                    on ? "border-[#8B5CF6] bg-[#8B5CF6]" : "border-muted-foreground/50",
                  )}
                >
                  {on && <Check className="size-3" />}
                </span>
                <span>
                  <span className="block text-[12px] font-medium">{label}</span>
                  <span className="block text-[11px] text-muted-foreground">
                    {id === "captions" && !hasCaptions
                      ? "Write captions first"
                      : NEEDS_CLICKS.includes(id) && project.clicks.length === 0
                        ? "Needs clicks in the recording"
                        : hint}
                  </span>
                </span>
              </button>
            );
          })}
        </fieldset>

        {videos && (
          <fieldset disabled={busy} className="flex flex-col gap-3">
            <Choice
              label="File type"
              value={format}
              options={[
                { value: "mp4", label: "MP4", title: "Plays everywhere" },
                { value: "webm", label: "WebM", title: "Smaller, for websites" },
                { value: "mov", label: "ProRes", title: "Very large, for further editing" },
              ]}
              onChange={setFormat}
            />
            <Choice
              label="Resolution"
              value={resolution}
              options={[
                { value: 720, label: "720p" },
                { value: 1080, label: "1080p" },
                { value: 1440, label: "1440p" },
                { value: 2160, label: "4K" },
                { value: 0, label: "Original" },
              ]}
              onChange={setResolution}
            />
            <div className="grid grid-cols-2 gap-3">
              <Choice
                label="Frames per second"
                value={fps}
                options={[24, 30, 60].map((value) => ({ value, label: value }))}
                onChange={setFps}
              />
              <Choice
                label="Quality"
                value={quality}
                options={[
                  { value: "small", label: "Small" },
                  { value: "balanced", label: "Good" },
                  { value: "best", label: "Best" },
                ]}
                onChange={setQuality}
              />
            </div>
          </fieldset>
        )}

        <div>
          <p className="mb-1.5 text-[12px] text-muted-foreground">Save in</p>
          <button
            type="button"
            disabled={busy}
            onClick={() => void pickFolder()}
            className={cn(fieldClass, "flex items-center gap-2 text-left hover:bg-secondary/50")}
          >
            <FolderOpen className="size-3.5 shrink-0 text-muted-foreground" />
            <span className="truncate">{folder}</span>
          </button>
        </div>

        <div className="sticky -bottom-5 -mx-5 -mb-5 flex flex-col gap-3 border-t border-border bg-card p-5">
        {edit.voiceover.some((line) => !line.file && line.text.trim()) && (
          <p role="status" className="text-[12px] text-amber-400">
            Part of the voiceover has not been spoken yet and will be silent. Press Speak under Sound first.
          </p>
        )}
        {saved.length > 0 && (
          <ul className="flex flex-col gap-1.5">
            {saved.map(({ id, path }) => (
              <li key={path} className="flex items-center gap-2 text-[12px]">
                <Check className="size-3.5 shrink-0 text-emerald-400" />
                <span className="min-w-0 flex-1 truncate" title={path}>
                  {NEEDS_CLICKS.includes(id) ? label(id) : path.split(/[/\\]/).pop()}
                </span>
                <Button
                  variant="outline"
                  size="xs"
                  onClick={() => showInFolder(path).catch((e) => toast.error(String(e)))}
                >
                  Show in folder
                </Button>
              </li>
            ))}
          </ul>
        )}

        {busy ? (
          <div className="flex items-center gap-3">
            <div className="min-w-0 flex-1">
              <p role="status" className="mb-1.5 flex justify-between text-[12px]">
                <span>{label(current)}</span>
                <span className="tabular-nums text-muted-foreground">
                  {Math.round(progress.value * 100)}%
                  {progress.value > 0.03 && progress.value < 1 &&
                    ` · ${clock(progress.secondsLeft)} left`}
                </span>
              </p>
              <div className="h-1.5 overflow-hidden rounded-full bg-secondary">
                <div className="h-full bg-[#8B5CF6]" style={{ width: `${progress.value * 100}%` }} />
              </div>
            </div>
            {["guide", "demo", "captions"].includes(current) ? (
              <Loader2 className="size-4 animate-spin" />
            ) : (
              <Button variant="outline" size="sm" onClick={() => void cancelExport()}>
                Cancel
              </Button>
            )}
          </div>
        ) : (
          <Button
            size="lg"
            className="bg-[#7C3AED] text-white hover:bg-[#6D28D9]"
            disabled={!wanted.some((id) => !unavailable(id))}
            onClick={() => void start()}
          >
            {saved.length ? "Export again" : "Export"}
          </Button>
        )}
        </div>
      </div>
    </div>
  );
}
