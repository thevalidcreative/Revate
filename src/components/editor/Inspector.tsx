import { useEffect, useState } from "react";
import type { ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Camera,
  Captions,
  Crop,
  EyeOff,
  Gauge,
  ImagePlus,
  Mouse,
  Palette,
  Scissors,
  Shapes,
  Sparkles,
  Trash2,
  Volume2,
  ZoomIn,
} from "lucide-react";
import { toast } from "sonner";

import {
  Choice,
  Color,
  Section,
  Slider,
  Toggle,
  fieldClass,
  selectClass,
} from "@/components/editor/controls";
import type { Selection } from "@/components/editor/Timeline";
import { Button } from "@/components/ui/button";
import type { Change } from "@/hooks/useEditor";
import {
  cancelTask,
  findSecrets,
  importBackground,
  listPresets,
  makeCaptions,
  savePreset,
  suggestPace,
  useAppEvent,
} from "@/lib/tauri";
import { clock, cutRange, totalLength } from "@/lib/time";
import { cn } from "@/lib/utils";
import type { Edit, Overlay, OverlayKind, ProjectData, Zoom } from "@/types/app";

/** Same colours as `render/art.rs`, for the swatches. */
const GRADIENTS: [string, string][] = [
  ["aurora", "linear-gradient(135deg,#7c5cff,#ff6ec4 55%,#ffb36b)"],
  ["ocean", "linear-gradient(135deg,#0fb5d6,#1f6feb 55%,#0b3a7a)"],
  ["sunset", "linear-gradient(135deg,#ff9a5a,#ff5e7e 50%,#8a2be2)"],
  ["forest", "linear-gradient(135deg,#a6d86b,#2fae7a 50%,#0f4c5c)"],
  ["candy", "linear-gradient(135deg,#ffd6e8,#ff9ec7 50%,#b5c7ff)"],
  ["mint", "linear-gradient(135deg,#ecfff8,#9be7d1 50%,#b8e3ff)"],
  ["paper", "linear-gradient(135deg,#ffffff,#f3dfd3 60%,#dfe7f2)"],
  ["ember", "linear-gradient(135deg,#ff5722,#7a1f1f 55%,#4a148c)"],
  ["midnight", "linear-gradient(135deg,#1b2a6b,#070b1f 55%,#3b1d77)"],
  ["graphite", "linear-gradient(135deg,#464a5c,#16161c 60%,#3a3a48)"],
];

const TABS = [
  { id: "look", label: "Look", icon: Palette },
  { id: "cursor", label: "Cursor", icon: Mouse },
  { id: "zoom", label: "Zoom", icon: ZoomIn },
  { id: "camera", label: "Webcam", icon: Camera },
  { id: "sound", label: "Sound", icon: Volume2 },
  { id: "captions", label: "Captions", icon: Captions },
  { id: "callouts", label: "Callouts", icon: Shapes },
  { id: "smart", label: "Smart", icon: Sparkles },
] as const;
type Tab = (typeof TABS)[number]["id"];

export interface InspectorProps {
  project: ProjectData;
  edit: Edit;
  zooms: Zoom[];
  /** Playhead, in recording time. */
  sourceTime: number;
  change: Change;
  changeZooms: (update: (zooms: Zoom[]) => void) => void;
  selection: Selection;
  onSelect: (selection: Selection) => void;
  /** Step past the fade-in of something just added at the playhead. */
  onReveal: () => void;
  onRemove: () => void;
  onCrop: () => void;
  picking: boolean;
  onPickFocus: () => void;
}

export function Inspector(props: InspectorProps) {
  const [tab, setTab] = useState<Tab>("look");
  const { edit, change, selection } = props;

  // Selecting something on the timeline shows the settings that belong to it.
  const kind = selection?.kind;
  useEffect(() => {
    if (kind === "zoom") setTab("zoom");
    if (kind === "overlay") setTab("callouts");
    if (kind === "cue") setTab("captions");
  }, [kind, selection?.index]);

  return (
    <aside className="flex w-[348px] shrink-0 border-l border-border">
      <div className="min-w-0 flex-1 overflow-y-auto">
        {selection?.kind === "clip" && <ClipPanel {...props} />}
        {tab === "look" && <LookPanel {...props} />}
        {tab === "cursor" && <CursorPanel edit={edit} change={change} />}
        {tab === "zoom" && <ZoomPanel {...props} />}
        {tab === "camera" && <CameraPanel {...props} />}
        {tab === "sound" && <SoundPanel {...props} />}
        {tab === "captions" && <CaptionsPanel {...props} />}
        {tab === "callouts" && <CalloutsPanel {...props} />}
        {tab === "smart" && <SmartPanel {...props} />}
      </div>
      <nav
        role="tablist"
        aria-label="Settings"
        className="flex w-[68px] shrink-0 flex-col gap-1 border-l border-border p-1.5"
      >
        {TABS.map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            type="button"
            role="tab"
            aria-selected={tab === id}
            onClick={() => setTab(id)}
            className={cn(
              "flex flex-col items-center gap-1 rounded-lg py-2 text-[10px] font-medium transition-colors focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
              tab === id
                ? "bg-secondary text-foreground"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            <Icon className="size-4" />
            {label}
          </button>
        ))}
      </nav>
    </aside>
  );
}

function RemoveButton({ onClick }: { onClick: () => void }) {
  return (
    <Button variant="ghost" size="icon-xs" aria-label="Delete" title="Delete" onClick={onClick}>
      <Trash2 />
    </Button>
  );
}

function ClipPanel({ edit, change, selection, onRemove }: InspectorProps) {
  const index = selection?.index ?? 0;
  const clip = edit.clips[index];
  if (!clip) return null;
  return (
    <Section
      title="Selected clip"
      action={edit.clips.length > 1 && <RemoveButton onClick={onRemove} />}
    >
      <Choice
        label="Speed"
        value={clip.speed}
        options={[0.5, 1, 1.5, 2, 4, 8].map((speed) => ({
          value: speed,
          label: `${speed}×`,
        }))}
        onChange={(speed) => change((d) => void (d.clips[index].speed = speed))}
      />
    </Section>
  );
}

function LookPanel({ project, edit, change, onCrop }: InspectorProps) {
  const { frame } = edit;
  const set = (update: Partial<Edit["frame"]>) =>
    change((d) => void Object.assign(d.frame, update));
  const [presets, setPresets] = useState<Record<string, Edit>>({});
  const [name, setName] = useState("");
  useEffect(() => {
    listPresets().then(setPresets).catch(console.error);
  }, []);

  const addPicture = async () => {
    const path = await open({
      filters: [{ name: "Pictures", extensions: ["png", "jpg", "jpeg"] }],
    });
    if (typeof path !== "string") return;
    try {
      set({ image: await importBackground(project.id, path), background: "image" });
    } catch (error) {
      toast.error(String(error));
    }
  };
  const store = async (key: string, value: Edit | null) => {
    try {
      setPresets(await savePreset(key, value));
      setName("");
    } catch (error) {
      toast.error(String(error));
    }
  };

  return (
    <>
      <Section title="Format">
        <Choice
          value={frame.aspect}
          options={[
            { value: "source", label: "Original" },
            { value: "16:9", label: "16:9" },
            { value: "9:16", label: "9:16" },
            { value: "1:1", label: "1:1" },
            { value: "4:5", label: "4:5" },
          ]}
          onChange={(aspect) =>
            // Tall formats are unreadable unless they follow the action.
            set({ aspect, fill: aspect === "9:16" || aspect === "4:5" })
          }
        />
        <Toggle
          label="Fill and follow the cursor"
          hint="Crops the sides instead of shrinking the recording"
          checked={frame.fill}
          disabled={frame.aspect === "source"}
          onChange={(fill) => set({ fill })}
        />
        <div className="flex gap-2">
          <Button variant="outline" size="sm" className="flex-1" onClick={onCrop}>
            <Crop /> Crop
          </Button>
          {frame.crop && (
            <Button variant="ghost" size="sm" onClick={() => set({ crop: null })}>
              Reset
            </Button>
          )}
        </div>
      </Section>

      <Section title="Background">
        <Choice
          value={frame.background}
          options={[
            { value: "gradient", label: "Gradient" },
            { value: "color", label: "Colour" },
            { value: "image", label: "Picture" },
            { value: "none", label: "None" },
          ]}
          onChange={(background) =>
            background === "image" && !frame.image
              ? void addPicture()
              : set({ background })
          }
        />
        {frame.background === "gradient" && (
          <div className="grid grid-cols-5 gap-2">
            {GRADIENTS.map(([id, css]) => (
              <button
                key={id}
                type="button"
                aria-label={id}
                title={id}
                onClick={() => set({ gradient: id })}
                className={cn(
                  "aspect-square rounded-lg focus-visible:outline-2",
                  frame.gradient === id && "ring-2 ring-white ring-offset-2 ring-offset-background",
                )}
                style={{ background: css }}
              />
            ))}
          </div>
        )}
        {frame.background === "color" && (
          <Color label="Colour" value={frame.color} onChange={(color) => set({ color })} />
        )}
        {frame.background === "image" && (
          <Button variant="outline" size="sm" onClick={() => void addPicture()}>
            <ImagePlus /> Choose another picture
          </Button>
        )}
        {frame.background !== "none" && (
          <>
            {frame.background !== "color" && (
              <Slider label="Blur" value={frame.blur} onChange={(blur) => set({ blur })} />
            )}
            <Slider label="Padding" value={frame.padding} max={0.25} onChange={(padding) => set({ padding })} />
            <Slider
              label="Rounded corners"
              value={frame.radius}
              max={0.08}
              step={0.002}
              format={(v) => `${Math.round((v / 0.08) * 100)}%`}
              onChange={(radius) => set({ radius })}
            />
            <Slider label="Shadow" value={frame.shadow} onChange={(shadow) => set({ shadow })} />
          </>
        )}
      </Section>

      <Section title="Presets">
        {Object.entries(presets).map(([key, preset]) => (
          <div key={key} className="flex items-center gap-1">
            <Button
              variant="outline"
              size="sm"
              className="min-w-0 flex-1 justify-start"
              onClick={() =>
                change((d) => {
                  // Everything about style; nothing about this recording.
                  Object.assign(d, {
                    ...preset,
                    name: d.name,
                    clips: d.clips,
                    overlays: d.overlays,
                    zoom: { ...preset.zoom, auto: d.zoom.auto, items: d.zoom.items },
                    captions: { ...preset.captions, cues: d.captions.cues },
                    frame: {
                      ...preset.frame,
                      crop: d.frame.crop,
                      // Pictures live inside one project.
                      background: preset.frame.background === "image" ? "gradient" : preset.frame.background,
                      image: d.frame.image,
                    },
                  });
                })
              }
            >
              <span className="truncate">{key}</span>
            </Button>
            <RemoveButton onClick={() => void store(key, null)} />
          </div>
        ))}
        <form
          className="flex gap-2"
          onSubmit={(event) => {
            event.preventDefault();
            if (name.trim()) void store(name.trim(), edit);
          }}
        >
          <input
            className={fieldClass}
            value={name}
            placeholder="Name this look"
            aria-label="Preset name"
            onChange={(event) => setName(event.target.value)}
          />
          <Button type="submit" size="sm" variant="secondary" disabled={!name.trim()}>
            Save
          </Button>
        </form>
      </Section>
    </>
  );
}

function CursorPanel({ edit, change }: { edit: Edit; change: Change }) {
  const { cursor } = edit;
  const set = (update: Partial<Edit["cursor"]>) =>
    change((d) => void Object.assign(d.cursor, update));
  const off = !cursor.visible;
  return (
    <>
      <Section
        title="Cursor"
        action={<Toggle label="" checked={cursor.visible} onChange={(visible) => set({ visible })} />}
      >
        <Choice
          label="Style"
          value={cursor.style}
          options={[
            { value: "mac", label: "Dark" },
            { value: "light", label: "Light" },
            { value: "accent", label: "Colour" },
            { value: "outline", label: "Outline" },
            { value: "dot", label: "Dot" },
          ]}
          onChange={(style) => set({ style })}
        />
        <Color label="Cursor and click colour" value={cursor.color} onChange={(color) => set({ color })} />
        <Slider label="Size" min={0.5} max={5} step={0.1} value={cursor.size} format={(v) => `${v.toFixed(1)}×`} disabled={off} onChange={(size) => set({ size })} />
        <Slider label="Smoothness" value={cursor.smoothing} disabled={off} onChange={(smoothing) => set({ smoothing })} />
        <Slider label="Motion blur" value={cursor.motionBlur} disabled={off} onChange={(motionBlur) => set({ motionBlur })} />
        <Toggle label="Change shape over links and text" checked={cursor.shapes} disabled={off} onChange={(shapes) => set({ shapes })} />
        <Toggle label="Hide when not moving" checked={cursor.hideIdle} disabled={off} onChange={(hideIdle) => set({ hideIdle })} />
        <Toggle label="Spotlight around the cursor" checked={cursor.spotlight} disabled={off} onChange={(spotlight) => set({ spotlight })} />
      </Section>
      <Section title="Clicks and keys">
        <Choice
          label="Click effect"
          value={cursor.clickEffect}
          options={[
            { value: "ring", label: "Ring" },
            { value: "pulse", label: "Pulse" },
            { value: "burst", label: "Burst" },
            { value: "none", label: "None" },
          ]}
          onChange={(clickEffect) => set({ clickEffect })}
        />
        <Toggle label="Press animation" checked={cursor.press} disabled={off} onChange={(press) => set({ press })} />
        <Toggle label="Show keyboard shortcuts" checked={edit.showKeys} onChange={(on) => change((d) => void (d.showKeys = on))} />
        <Toggle label="Click sounds" checked={cursor.clickSound} onChange={(clickSound) => set({ clickSound })} />
        <Toggle label="Typing sounds" checked={cursor.keySound} onChange={(keySound) => set({ keySound })} />
        <Slider label="Sound volume" value={cursor.soundVolume} disabled={!cursor.clickSound && !cursor.keySound} onChange={(soundVolume) => set({ soundVolume })} />
      </Section>
    </>
  );
}

function ZoomPanel(props: InspectorProps) {
  const { edit, change, changeZooms, zooms, selection, onRemove, picking, onPickFocus } = props;
  const { zoom } = edit;
  const set = (update: Partial<Edit["zoom"]>) =>
    change((d) => void Object.assign(d.zoom, update));
  const index = selection?.kind === "zoom" ? selection.index : -1;
  const chosen = zooms[index];
  const update = (values: Partial<Zoom>) =>
    changeZooms((items) => void Object.assign(items[index], values));
  return (
    <>
      {chosen && (
        <Section title="Selected zoom" action={<RemoveButton onClick={onRemove} />}>
          <Slider label="Level" min={1.1} max={4} step={0.05} value={chosen.level} format={(v) => `${v.toFixed(2)}×`} onChange={(level) => update({ level })} />
          <Toggle label="Follow the cursor" checked={chosen.follow} onChange={(follow) => update({ follow })} />
          <Button variant={picking ? "default" : "outline"} size="sm" onClick={onPickFocus}>
            {picking ? "Click the preview…" : "Choose where to zoom"}
          </Button>
        </Section>
      )}
      <Section
        title="Zoom"
        action={<Toggle label="" checked={zoom.enabled} onChange={(enabled) => set({ enabled })} />}
      >
        <p className="text-[12px] text-muted-foreground">
          {zoom.auto
            ? "Zooms are planned from your clicks and typing. Move or change one to take over."
            : "You are editing zooms by hand. Press Z to add one at the playhead."}
        </p>
        {!zoom.auto && (
          <Button variant="outline" size="sm" onClick={() => set({ auto: true, items: [] })}>
            Go back to automatic zooms
          </Button>
        )}
        <Slider label="Zoom strength" min={0.2} max={2} step={0.05} value={zoom.strength} disabled={!zoom.auto} onChange={(strength) => set({ strength })} />
        <Slider label="Camera speed" value={zoom.speed} onChange={(speed) => set({ speed })} />
        <Slider label="Motion blur" value={zoom.motionBlur} onChange={(motionBlur) => set({ motionBlur })} />
      </Section>
    </>
  );
}

function Empty({ children }: { children: ReactNode }) {
  return <p className="px-4 py-6 text-[12px] text-muted-foreground">{children}</p>;
}

function CameraPanel({ project, edit, change }: InspectorProps) {
  const { camera } = edit;
  const set = (update: Partial<Edit["camera"]>) =>
    change((d) => void Object.assign(d.camera, update));
  if (!project.hasCamera) {
    return <Empty>This recording has no webcam. Turn one on in the recorder next time.</Empty>;
  }
  const corners: [string, number, number][] = [
    ["↖", 0.12, 0.16],
    ["↗", 0.88, 0.16],
    ["↙", 0.12, 0.84],
    ["↘", 0.88, 0.84],
  ];
  return (
    <Section
      title="Webcam"
      action={<Toggle label="" checked={camera.visible} onChange={(visible) => set({ visible })} />}
    >
      <Choice
        label="Shape"
        value={camera.shape}
        options={[
          { value: "circle", label: "Circle" },
          { value: "rounded", label: "Rounded" },
          { value: "square", label: "Square" },
        ]}
        onChange={(shape) => set({ shape })}
      />
      <Choice
        label="Corner (or drag it in the preview)"
        value={corners.find(([, x, y]) => x === camera.x && y === camera.y)?.[0] ?? ""}
        options={corners.map(([label]) => ({ value: label, label }))}
        onChange={(label) => {
          const corner = corners.find(([name]) => name === label);
          if (corner) set({ x: corner[1], y: corner[2] });
        }}
      />
      <Slider label="Size" min={0.08} max={0.8} value={camera.size} onChange={(size) => set({ size })} />
      <Slider label="Shadow" value={camera.shadow} onChange={(shadow) => set({ shadow })} />
      <Slider label="Border" value={camera.border} onChange={(border) => set({ border })} />
      {camera.border > 0 && (
        <Color label="Border colour" value={camera.borderColor} onChange={(borderColor) => set({ borderColor })} />
      )}
      <Toggle label="Mirror" checked={camera.mirror} onChange={(mirror) => set({ mirror })} />
      <Toggle label="Shrink while zoomed in" checked={camera.shrinkOnZoom} onChange={(shrinkOnZoom) => set({ shrinkOnZoom })} />
    </Section>
  );
}

function SoundPanel({ project, edit, change }: InspectorProps) {
  const { audio } = edit;
  const set = (update: Partial<Edit["audio"]>) =>
    change((d) => void Object.assign(d.audio, update));
  if (!project.hasSound) {
    return <Empty>This recording has no sound. Click sounds are under Cursor.</Empty>;
  }
  const single = !project.hasMic && !project.hasSystem;
  return (
    <Section title="Sound">
      <Toggle label="Mute everything" checked={audio.muted} onChange={(muted) => set({ muted })} />
      {(project.hasMic || single) && (
        <Slider label={single ? "Volume" : "Microphone"} max={2} value={audio.mic} disabled={audio.muted} onChange={(mic) => set({ mic })} />
      )}
      {project.hasSystem && (
        <Slider label="Computer audio" max={2} value={audio.system} disabled={audio.muted} onChange={(system) => set({ system })} />
      )}
      {project.hasMic && (
        <Toggle
          label="Clean up my voice"
          hint="Removes background noise and evens out the volume"
          checked={audio.enhanceVoice}
          disabled={audio.muted}
          onChange={(enhanceVoice) => set({ enhanceVoice })}
        />
      )}
    </Section>
  );
}

/** Progress of a long assistant job, with a way to stop it. */
function useTask(name: string) {
  const [state, setState] = useState<{ phase: string; value: number } | null>(null);
  useAppEvent<{ task: string; phase: string; value: number }>("task-progress", (event) => {
    if (event.task === name) setState((old) => old && { phase: event.phase, value: event.value });
  });
  const run = async (job: () => Promise<void>) => {
    setState({ phase: "work", value: 0 });
    try {
      await job();
    } catch (error) {
      if (!String(error).includes("cancelled")) toast.error(String(error));
    } finally {
      setState(null);
    }
  };
  const bar = state && (
    <div className="flex items-center gap-2">
      <div className="min-w-0 flex-1">
        <p className="mb-1 text-[11px] text-muted-foreground" role="status">
          {state.phase === "download" ? "Downloading the model (first time only)" : "Working on this computer"}
          {` · ${Math.round(state.value * 100)}%`}
        </p>
        <div className="h-1.5 overflow-hidden rounded-full bg-secondary">
          <div className="h-full bg-[#8B5CF6]" style={{ width: `${state.value * 100}%` }} />
        </div>
      </div>
      <Button variant="ghost" size="xs" onClick={() => void cancelTask()}>
        Stop
      </Button>
    </div>
  );
  return { busy: state !== null, run, bar };
}

function CaptionsPanel(props: InspectorProps) {
  const { project, edit, change, selection, onSelect, onRemove, sourceTime } = props;
  const { captions } = edit;
  const set = (update: Partial<Edit["captions"]>) =>
    change((d) => void Object.assign(d.captions, update));
  const task = useTask("captions");
  const [model, setModel] = useState("balanced");
  const [language, setLanguage] = useState("");
  const [translate, setTranslate] = useState(false);
  const index = selection?.kind === "cue" ? selection.index : -1;
  const cue = captions.cues[index];

  const create = () =>
    task.run(async () => {
      const cues = await makeCaptions(project.id, model, language || null, translate);
      if (cues.length === 0) toast("No speech was found in this recording.");
      else set({ cues, visible: true });
    });

  return (
    <>
      {cue && (
        <Section title={`Caption at ${clock(cue.start, true)}`} action={<RemoveButton onClick={onRemove} />}>
          <textarea
            className={cn(fieldClass, "min-h-20 resize-y")}
            aria-label="Caption text"
            value={cue.text}
            onChange={(event) =>
              change((d) => void (d.captions.cues[index].text = event.target.value))
            }
          />
          <Button
            variant="outline"
            size="sm"
            onClick={() => {
              onSelect(null);
              change((d) => {
                d.clips = cutRange(d.clips, cue.start, cue.end);
                d.captions.cues.splice(index, 1);
              });
            }}
          >
            <Scissors /> Cut these words from the video
          </Button>
        </Section>
      )}
      <Section title="Write captions from speech">
        <Choice
          label="Accuracy"
          value={model}
          options={[
            { value: "fast", label: "Fast", title: "78 MB model" },
            { value: "balanced", label: "Balanced", title: "148 MB model" },
            { value: "best", label: "Best", title: "574 MB model" },
          ]}
          onChange={setModel}
        />
        <label className="text-[12px] text-muted-foreground">
          Spoken language
          <select className={cn(selectClass, "mt-1.5 text-foreground")} value={language} onChange={(event) => setLanguage(event.target.value)}>
            <option value="">Detect automatically</option>
            {[
              ["en", "English"], ["es", "Spanish"], ["fr", "French"], ["de", "German"],
              ["pt", "Portuguese"], ["it", "Italian"], ["nl", "Dutch"], ["pl", "Polish"],
              ["tr", "Turkish"], ["ru", "Russian"], ["ar", "Arabic"], ["hi", "Hindi"],
              ["ja", "Japanese"], ["ko", "Korean"], ["zh", "Chinese"], ["yo", "Yoruba"],
            ].map(([code, label]) => (
              <option key={code} value={code}>{label}</option>
            ))}
          </select>
        </label>
        <Toggle label="Translate to English" checked={translate} onChange={setTranslate} />
        {task.bar ?? (
          <Button size="sm" disabled={!project.hasSound} onClick={() => void create()}>
            <Captions /> {captions.cues.length ? "Write them again" : "Write captions"}
          </Button>
        )}
        <p className="text-[11px] text-muted-foreground">
          Runs on this computer. Your voice is never uploaded.
        </p>
      </Section>
      <Section
        title="Appearance"
        action={<Toggle label="" checked={captions.visible} onChange={(visible) => set({ visible })} />}
      >
        <Choice
          value={captions.style}
          options={[
            { value: "box", label: "Box" },
            { value: "outline", label: "Outline" },
            { value: "highlight", label: "Word by word" },
          ]}
          onChange={(style) => set({ style })}
        />
        <Slider label="Size" min={0.5} max={2} value={captions.size} onChange={(size) => set({ size })} />
        <Slider label="Height on screen" min={0.08} max={0.95} value={captions.y} onChange={(y) => set({ y })} />
        <Color label="Text colour" value={captions.color} onChange={(color) => set({ color })} />
        <Button
          variant="outline"
          size="sm"
          onClick={() => {
            const start = Math.min(sourceTime, Math.max(0, project.duration - 0.5));
            const cues = [...captions.cues, { start, end: Math.min(start + 2.5, project.duration), text: "New caption" }];
            cues.sort((a, b) => a.start - b.start);
            set({ cues, visible: true });
            onSelect({ kind: "cue", index: cues.findIndex((c) => c.start === start) });
          }}
        >
          Add a caption at the playhead
        </Button>
      </Section>
    </>
  );
}

const CALLOUTS: { kind: OverlayKind; label: string; width: number; height: number }[] = [
  { kind: "text", label: "Text", width: 0.3, height: 0.09 },
  { kind: "arrow", label: "Arrow", width: 0.14, height: -0.14 },
  { kind: "box", label: "Box", width: 0.22, height: 0.12 },
  { kind: "spotlight", label: "Spotlight", width: 0.3, height: 0.2 },
  { kind: "blur", label: "Blur", width: 0.25, height: 0.08 },
  { kind: "pixelate", label: "Pixelate", width: 0.25, height: 0.08 },
  { kind: "hide", label: "Hide", width: 0.25, height: 0.08 },
];

function CalloutsPanel(props: InspectorProps) {
  const { project, edit, change, selection, onSelect, onRemove, onReveal, sourceTime } = props;
  const index = selection?.kind === "overlay" ? selection.index : -1;
  const chosen = edit.overlays[index];
  const update = (values: Partial<Overlay>) =>
    change((d) => void Object.assign(d.overlays[index], values));
  const add = ({ kind, width, height }: (typeof CALLOUTS)[number]) => {
    const start = Math.min(sourceTime, Math.max(0, project.duration - 0.5));
    change((d) => {
      d.overlays.push({
        kind,
        start,
        end: Math.min(start + 3, project.duration),
        x: 0.5 - width / 2,
        y: 0.5 - height / 2,
        width,
        height,
        text: kind === "text" ? "Your text" : "",
        color: kind === "text" ? "#ffffff" : "#ff5e7e",
        source: "",
      });
    });
    onSelect({ kind: "overlay", index: edit.overlays.length });
    onReveal();
  };
  return (
    <>
      {chosen && (
        <Section title="Selected callout" action={<RemoveButton onClick={onRemove} />}>
          {chosen.kind === "text" && (
            <textarea
              className={cn(fieldClass, "min-h-16 resize-y")}
              aria-label="Callout text"
              value={chosen.text}
              onChange={(event) => update({ text: event.target.value })}
            />
          )}
          {["text", "arrow", "box"].includes(chosen.kind) && (
            <Color label="Colour" value={chosen.color} onChange={(color) => update({ color })} />
          )}
          <p className="text-[11px] text-muted-foreground">
            Drag it in the preview to place it, and on the timeline to time it.
          </p>
        </Section>
      )}
      <Section title="Point something out">
        <div className="grid grid-cols-2 gap-2">
          {CALLOUTS.slice(0, 4).map((item) => (
            <Button key={item.kind} variant="outline" size="sm" onClick={() => add(item)}>
              {item.label}
            </Button>
          ))}
        </div>
      </Section>
      <Section title="Cover something up">
        <div className="grid grid-cols-3 gap-2">
          {CALLOUTS.slice(4).map((item) => (
            <Button key={item.kind} variant="outline" size="sm" onClick={() => add(item)}>
              {item.label}
            </Button>
          ))}
        </div>
        <p className="text-[11px] text-muted-foreground">
          Use Hide for passwords and keys. Blurred or pixelated text can sometimes be recovered.
        </p>
      </Section>
    </>
  );
}

function SmartPanel({ project, edit, change }: InspectorProps) {
  const secrets = useTask("secrets");
  const [pacing, setPacing] = useState(false);
  const [wanted, setWanted] = useState({ keys: true, emails: true, cards: true });
  const found = edit.overlays.filter((o) => o.source === "secret").length;

  const pace = async () => {
    setPacing(true);
    try {
      const clips = await suggestPace(project.id);
      const saved = totalLength(edit.clips) - totalLength(clips);
      if (saved < 0.5) {
        toast("This recording is already well paced.");
      } else {
        change((d) => void (d.clips = clips));
        toast.success(`${clock(saved)} shorter. Undo if you prefer the original.`);
      }
    } catch (error) {
      toast.error(String(error));
    } finally {
      setPacing(false);
    }
  };

  const hide = () =>
    secrets.run(async () => {
      const covers = await findSecrets(project.id, wanted);
      change((d) => {
        d.overlays = [...d.overlays.filter((o) => o.source !== "secret"), ...covers];
      });
      if (covers.length === 0) toast("Nothing was found. Please still check before sharing.");
      else toast.success(`${covers.length} covered. Please check them before sharing.`);
    });

  return (
    <>
      <Section title="Automatic pacing">
        <p className="text-[12px] text-muted-foreground">
          Speeds up waiting, long typing and dead air. Parts where you speak stay at normal speed. This replaces your current cuts.
        </p>
        <Button size="sm" disabled={pacing} onClick={() => void pace()}>
          <Gauge /> {pacing ? "Looking through the recording…" : "Tighten the pace"}
        </Button>
      </Section>
      <Section title="Hide private details">
        <p className="text-[12px] text-muted-foreground">
          Reads the screen on this computer and covers what it finds. It can miss things, especially while scrolling, so check the result.
        </p>
        <Toggle label="Passwords and keys" checked={wanted.keys} onChange={(keys) => setWanted({ ...wanted, keys })} />
        <Toggle label="Email addresses" checked={wanted.emails} onChange={(emails) => setWanted({ ...wanted, emails })} />
        <Toggle label="Card numbers" checked={wanted.cards} onChange={(cards) => setWanted({ ...wanted, cards })} />
        {secrets.bar ?? (
          <Button size="sm" onClick={() => void hide()}>
            <EyeOff /> {found ? "Scan again" : "Scan and hide"}
          </Button>
        )}
      </Section>
    </>
  );
}
