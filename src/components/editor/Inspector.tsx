import { useEffect, useState } from "react";
import type { ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  Camera,
  Captions,
  Clapperboard,
  Crop,
  EyeOff,
  Gauge,
  AudioLines,
  Languages,
  ImagePlus,
  Mouse,
  Music,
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
import { useTask } from "@/hooks/useTask";
import {
  addFile,
  findSecrets,
  listPresets,
  makeCaptions,
  openEditor,
  savePreset,
  setEdit,
  speak,
  suggestPace,
  translateProject,
} from "@/lib/tauri";
import { LANGUAGES, SPOKEN, VOICES_ALL, speaksAll } from "@/lib/languages";
import { clock, cutRange, lineStart, toOutput, toSource, totalLength } from "@/lib/time";
import { cn } from "@/lib/utils";
import type { Cue, Edit, Grade, Line, Overlay, OverlayKind, ProjectData, Scene, Zoom } from "@/types/app";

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
  { id: "scenes", label: "Scenes", icon: Clapperboard },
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
  onReveal: (seconds: number) => void;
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
    if (kind === "scene") setTab("scenes");
    if (kind === "overlay") setTab("callouts");
    if (kind === "cue") setTab("captions");
    if (kind === "line") setTab("sound");
  }, [kind, selection?.index]);

  return (
    <aside className="flex w-[348px] shrink-0 border-l border-border">
      <div className="min-w-0 flex-1 overflow-y-auto">
        {selection?.kind === "clip" && <ClipPanel {...props} />}
        {tab === "look" && <LookPanel {...props} />}
        {tab === "cursor" && <CursorPanel edit={edit} change={change} />}
        {tab === "zoom" && <ZoomPanel {...props} />}
        {tab === "scenes" && <ScenesPanel {...props} />}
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
      {index > 0 && (
        <Choice
          label="Transition into this clip"
          columns={4}
          value={clip.transition}
          options={[
            { value: "cut", label: "None" },
            { value: "fade", label: "Fade" },
            { value: "black", label: "Black" },
            { value: "white", label: "White" },
            { value: "push", label: "Push" },
            { value: "wipe", label: "Wipe" },
            { value: "zoom", label: "Zoom" },
          ]}
          onChange={(transition) => change((d) => void (d.clips[index].transition = transition))}
        />
      )}
      <Toggle
        label="Mute this clip"
        checked={clip.muted}
        onChange={(muted) => change((d) => void (d.clips[index].muted = muted))}
      />
    </Section>
  );
}

const PLAIN: Grade = { exposure: 0, contrast: 0, saturation: 0, warmth: 0, fade: 0 };
const GRADES: [string, Grade][] = [
  ["None", PLAIN],
  ["Vivid", { ...PLAIN, contrast: 0.2, saturation: 0.35 }],
  ["Warm", { ...PLAIN, warmth: 0.5, contrast: 0.08 }],
  ["Cool", { ...PLAIN, warmth: -0.45, contrast: 0.08 }],
  ["Film", { ...PLAIN, fade: 0.6, saturation: -0.2, warmth: 0.15 }],
  ["Mono", { ...PLAIN, saturation: -1, contrast: 0.2 }],
];

function GradeSection({ value, onChange }: { value: Grade; onChange: (value: Grade) => void }) {
  const same = (grade: Grade) =>
    (Object.keys(PLAIN) as (keyof Grade)[]).every((key) => grade[key] === value[key]);
  const signed = (v: number) => `${v > 0 ? "+" : ""}${Math.round(v * 100)}`;
  const slider = (label: string, key: keyof Grade, min = -1) => (
    <Slider label={label} min={min} step={0.02} format={signed} value={value[key]} onChange={(v) => onChange({ ...value, [key]: v })} />
  );
  return (
    <Section title="Colour">
      <Choice
        columns={3}
        value={GRADES.find(([, grade]) => same(grade))?.[0] ?? ""}
        options={GRADES.map(([label]) => ({ value: label, label }))}
        onChange={(label) => onChange(GRADES.find(([name]) => name === label)?.[1] ?? PLAIN)}
      />
      {slider("Brightness", "exposure")}
      {slider("Contrast", "contrast")}
      {slider("Saturation", "saturation")}
      {slider("Warmth", "warmth")}
      {slider("Fade", "fade", 0)}
    </Section>
  );
}

const SCENES: { label: string; hint: string; camera: boolean; scene: Partial<Scene> }[] = [
  { label: "Webcam only", hint: "Fills the video", camera: true, scene: { layout: "camera" } },
  { label: "Side by side", hint: "Screen and webcam", camera: true, scene: { layout: "split" } },
  { label: "No webcam", hint: "Just the screen", camera: true, scene: { layout: "screen" } },
  { label: "Turn left", hint: "3D view", camera: false, scene: { turn: -0.6, tilt: 0.15 } },
  { label: "Turn right", hint: "3D view", camera: false, scene: { turn: 0.6, tilt: 0.15 } },
  { label: "Lean back", hint: "3D view", camera: false, scene: { tilt: 0.7 } },
];

function ScenesPanel(props: InspectorProps) {
  const { project, edit, change, selection, onSelect, onRemove, onReveal, sourceTime } = props;
  const index = selection?.kind === "scene" ? selection.index : -1;
  const chosen = edit.scenes[index];
  const update = (values: Partial<Scene>) =>
    change((d) => void Object.assign(d.scenes[index], values));
  const add = (values: Partial<Scene>) => {
    const start = Math.min(sourceTime, Math.max(0, project.duration - 0.6));
    const next = edit.scenes.find((s) => s.start > start)?.start ?? project.duration;
    if (edit.scenes.some((s) => start >= s.start && start < s.end) || next - start < 0.5) {
      toast("There is already a scene here.");
      return;
    }
    const scene = { start, end: Math.min(start + 4, next), layout: "normal", turn: 0, tilt: 0, ...values };
    change((d) => {
      d.scenes.push(scene);
      d.scenes.sort((a, b) => a.start - b.start);
    });
    onSelect({ kind: "scene", index: edit.scenes.filter((s) => s.start < start).length });
    onReveal(0.8);
  };
  const degrees = (v: number) => `${Math.round(v * 29)}°`;
  return (
    <>
      {chosen && (
        <Section title="Selected scene" action={<RemoveButton onClick={onRemove} />}>
          {project.hasCamera && (
            <Choice
              label="Layout"
              value={chosen.layout}
              options={[
                { value: "normal", label: "Normal" },
                { value: "camera", label: "Webcam" },
                { value: "split", label: "Split" },
                { value: "screen", label: "Screen" },
              ]}
              onChange={(layout) => update({ layout })}
            />
          )}
          <Slider label="Turn" min={-1} step={0.02} value={chosen.turn} format={degrees} onChange={(turn) => update({ turn })} />
          <Slider label="Lean" min={-1} step={0.02} value={chosen.tilt} format={degrees} onChange={(tilt) => update({ tilt })} />
        </Section>
      )}
      <Section title="Add a scene at the playhead">
        <div className="grid grid-cols-2 gap-2">
          {SCENES.filter((s) => project.hasCamera || !s.camera).map(({ label, hint, scene }) => (
            <Button key={label} variant="outline" className="h-auto flex-col gap-0.5 py-2" onClick={() => add(scene)}>
              <span className="text-[12px]">{label}</span>
              <span className="text-[11px] font-normal text-muted-foreground">{hint}</span>
            </Button>
          ))}
        </div>
        <p className="text-[11px] text-muted-foreground">
          {project.hasCamera
            ? "The video glides into each scene and back out."
            : "The video glides into each scene and back out. Record with a webcam for webcam scenes."}
        </p>
      </Section>
    </>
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
      set({ image: await addFile(project.id, path, "background"), background: "image" });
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
          columns={4}
          value={frame.aspect}
          options={[
            { value: "source", label: "Original" },
            { value: "16:9", label: "16:9" },
            { value: "9:16", label: "9:16" },
            { value: "1:1", label: "1:1" },
            { value: "4:5", label: "4:5" },
            { value: "4:3", label: "4:3" },
            { value: "21:9", label: "21:9" },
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
            <Slider label="Border" value={frame.border} onChange={(border) => set({ border })} />
            {frame.border > 0 && (
              <Color label="Border colour" value={frame.borderColor} onChange={(borderColor) => set({ borderColor })} />
            )}
          </>
        )}
      </Section>

      {frame.background !== "none" && !frame.fill && (
        <Section title="Window around it">
          <Choice
            value={frame.window}
            options={[
              { value: "none", label: "None" },
              { value: "mac", label: "Mac" },
              { value: "windows", label: "Windows" },
              { value: "browser", label: "Browser" },
            ]}
            onChange={(window) => set({ window })}
          />
          {frame.window !== "none" && (
            <>
              <input
                className={fieldClass}
                value={frame.title}
                maxLength={90}
                aria-label={frame.window === "browser" ? "Address" : "Window title"}
                placeholder={frame.window === "browser" ? "Address, e.g. example.com" : "Window title"}
                onChange={(event) => set({ title: event.target.value })}
              />
              <Toggle label="Light window" checked={frame.lightWindow} onChange={(lightWindow) => set({ lightWindow })} />
            </>
          )}
        </Section>
      )}

      <GradeSection value={frame.grade} onChange={(grade) => set({ grade })} />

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
                    scenes: d.scenes,
                    audio: { ...preset.audio, music: d.audio.music },
                    zoom: { ...preset.zoom, auto: d.zoom.auto, items: d.zoom.items },
                    captions: { ...preset.captions, cues: d.captions.cues },
                    frame: {
                      ...preset.frame,
                      crop: d.frame.crop,
                      title: d.frame.title,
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
        {(cursor.clickSound || cursor.keySound) && (
          <Choice
            label="Sound"
            value={cursor.sound}
            options={[
              { value: "click", label: "Click" },
              { value: "soft", label: "Soft" },
              { value: "pop", label: "Pop" },
            ]}
            onChange={(sound) => set({ sound })}
          />
        )}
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
          <Toggle label="Jump instead of gliding" checked={chosen.instant} onChange={(instant) => update({ instant })} />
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
        <Toggle
          label="Frame what was clicked"
          hint="Shows the whole button, form or menu"
          checked={zoom.smart}
          disabled={!zoom.auto}
          onChange={(smart) => set({ smart })}
        />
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
    <>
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
        label="Room behind you"
        value={camera.background}
        options={[
          { value: "none", label: "Show" },
          { value: "blur", label: "Blur" },
          { value: "remove", label: "Remove" },
        ]}
        onChange={(background) => set({ background })}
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
    <GradeSection value={camera.grade} onChange={(grade) => set({ grade })} />
    </>
  );
}

function SoundPanel(props: InspectorProps) {
  const { project, edit, change } = props;
  const { audio } = edit;
  const set = (update: Partial<Edit["audio"]>) =>
    change((d) => void Object.assign(d.audio, update));
  const single = !project.hasMic && !project.hasSystem;
  const addMusic = async () => {
    const path = await open({
      filters: [{ name: "Music", extensions: ["mp3", "m4a", "aac", "wav", "flac", "ogg", "opus"] }],
    });
    if (typeof path !== "string") return;
    try {
      set({ music: await addFile(project.id, path, "music") });
    } catch (error) {
      toast.error(String(error));
    }
  };
  return (
    <>
    {project.hasSound ? (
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
    ) : (
      <Empty>This recording has no sound of its own. Click sounds are under Cursor.</Empty>
    )}
    <VoiceoverSection {...props} />
    <Section
      title="Music"
      action={audio.music && <RemoveButton onClick={() => set({ music: null })} />}
    >
      <Button variant="outline" size="sm" onClick={() => void addMusic()}>
        <Music /> {audio.music ? "Choose other music" : "Add music"}
      </Button>
      {audio.music ? (
        <>
          <Slider label="Volume" value={audio.musicVolume} disabled={audio.muted} onChange={(musicVolume) => set({ musicVolume })} />
          {(project.hasMic || (single && project.hasSound) || edit.voiceover.length > 0) && (
            <Toggle label="Quieter while someone speaks" checked={audio.duck} disabled={audio.muted} onChange={(duck) => set({ duck })} />
          )}
        </>
      ) : (
        <p className="text-[11px] text-muted-foreground">
          Repeats to the length of the video and fades out at the end.
        </p>
      )}
    </Section>
    </>
  );
}

const VOICES: [string, string][] = [
  ["heart", "Heart, warm"],
  ["bella", "Bella, lively"],
  ["sarah", "Sarah, calm"],
  ["nicole", "Nicole, whispering"],
  ["michael", "Michael, steady"],
  ["fenrir", "Fenrir, deep"],
  ["puck", "Puck, upbeat"],
];

/** Captions put back together into whole sentences. */
function sentences(cues: Cue[]): Cue[] {
  const out: Cue[] = [];
  for (const cue of cues) {
    const last = out.at(-1);
    const together = last && !/[.!?…]$/.test(last.text) && cue.start - last.end < 1;
    if (together && last.text.length + cue.text.length < 400) {
      last.text += ` ${cue.text.trim()}`;
      last.end = cue.end;
    } else {
      out.push({ ...cue, text: cue.text.trim() });
    }
  }
  return out.filter((cue) => /[\p{L}\p{N}]/u.test(cue.text));
}

function VoiceoverSection({ project, edit, change, selection, onSelect, onRemove, sourceTime }: InspectorProps) {
  const task = useTask("voiceover");
  const lines = edit.voiceover;
  const index = selection?.kind === "line" ? selection.index : -1;
  const line = lines[index];
  const waiting = lines.filter((l) => !l.file && l.text.trim());
  const voice = line?.voice ?? lines.at(-1)?.voice ?? "heart";
  const language = line?.language ?? lines.at(-1)?.language ?? "en";
  // What is said no longer matches the sound, so that has to be made again.
  const reword = (values: Partial<Line>) =>
    change((d) => void Object.assign(d.voiceover[index], values, { file: null, length: 0 }));

  const make = (wanted: Line[]) =>
    task.run(async () => {
      const asked = wanted.map(({ text, voice, speed, language }) => ({ text, voice, speed, language }));
      const spoken = await speak(project.id, asked);
      change((d) => {
        for (const l of d.voiceover) {
          // Lines may have moved or changed meanwhile.
          const at = asked.findIndex((a) => a.text === l.text && a.voice === l.voice && a.speed === l.speed && a.language === l.language);
          if (at >= 0) Object.assign(l, spoken[at]);
        }
      });
    });

  const add = () => {
    change((d) => void d.voiceover.push({ start: sourceTime, text: "", voice, speed: 1, language, file: null, length: 0 }));
    onSelect({ kind: "line", index: lines.length });
  };

  const readCaptions = () =>
    task.run(async () => {
      const said = sentences(edit.captions.cues);
      const spoken = await speak(project.id, said.map(({ text }) => ({ text, voice, speed: 1, language })));
      change((d) => {
        let free = 0;
        d.voiceover = said.flatMap(({ start, end, text }, i) => {
          const at = toOutput(d.clips, start, end)[0]?.[0];
          if (at === undefined) return [];
          // A line waits for the one before it to finish.
          const begin = Math.max(at, free);
          free = begin + spoken[i].length + 0.15;
          return [{ start: toSource(d.clips, begin), text, voice, speed: 1, language, ...spoken[i] }];
        });
        d.audio.mic = 0;
      });
      toast.success("The voiceover replaces your recorded voice. Undo to go back.");
    });

  const starts = line && lineStart(edit.clips, line);
  const over = line?.file && starts !== undefined ? starts + line.length - totalLength(edit.clips) : 0;
  return (
    <Section title="Voiceover" action={line && <RemoveButton onClick={onRemove} />}>
      {line && (
        <>
          <textarea
            key={index}
            autoFocus={!line.text}
            className={cn(fieldClass, "min-h-24 resize-y")}
            aria-label="What to say"
            placeholder="Type what to say"
            maxLength={5000}
            value={line.text}
            onChange={(event) => reword({ text: event.target.value })}
          />
          <label className="text-[12px] text-muted-foreground">
            Language
            <select
              className={cn(selectClass, "mt-1.5 text-foreground")}
              value={line.language}
              onChange={({ target: { value } }) =>
                reword({ language: value, voice: value === "en" || speaksAll(line.voice) ? line.voice : "woman1" })
              }
            >
              {SPOKEN.map(([code, name]) => (
                <option key={code} value={code}>{name}</option>
              ))}
            </select>
          </label>
          <label className="text-[12px] text-muted-foreground">
            Voice
            <select className={cn(selectClass, "mt-1.5 text-foreground")} value={line.voice} onChange={(event) => reword({ voice: event.target.value })}>
              {[...(line.language === "en" ? VOICES : []), ...VOICES_ALL].map(([id, label]) => (
                <option key={id} value={id}>{label}</option>
              ))}
            </select>
          </label>
          <Choice
            label="Pace"
            value={line.speed}
            options={[
              { value: 0.85, label: "Slow" },
              { value: 1, label: "Normal" },
              { value: 1.15, label: "Brisk" },
              { value: 1.3, label: "Fast" },
            ]}
            onChange={(speed) => reword({ speed })}
          />
          {over > 0.2 && (
            <p className="text-[11px] text-amber-400" role="status">
              The video ends {over.toFixed(1)} seconds before this line does. Move it earlier or shorten it.
            </p>
          )}
        </>
      )}
      {task.bar ??
        (waiting.length > 0 && (
          <Button size="sm" onClick={() => void make(waiting)}>
            <AudioLines /> {waiting.length === 1 ? "Speak it" : `Speak ${waiting.length} lines`}
          </Button>
        ))}
      <Button variant="outline" size="sm" onClick={add}>
        Add a line at the playhead
      </Button>
      {edit.captions.cues.length > 0 && !task.busy && (
        <Button variant="outline" size="sm" onClick={() => void readCaptions()}>
          Read my captions aloud
        </Button>
      )}
      {lines.length > 0 && (
        <Slider label="Volume" max={2} value={edit.audio.voiceover} disabled={edit.audio.muted} onChange={(voiceover) => change((d) => void (d.audio.voiceover = voiceover))} />
      )}
      <p className="text-[11px] text-muted-foreground">
        {speaksAll(voice)
          ? "Spoken on this computer. The first time downloads 400 MB of voices. Tell viewers that the voice is a computer's; its terms ask for that."
          : "Spoken on this computer. The first time downloads a 170 MB voice."}
      </p>
    </Section>
  );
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
  const add = ({ kind, width, height }: Omit<(typeof CALLOUTS)[number], "label">, file: string | null = null) => {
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
        style: "box",
        animation: kind === "text" ? "pop" : "fade",
        file,
        source: "",
      });
    });
    onSelect({ kind: "overlay", index: edit.overlays.length });
    onReveal(kind === "text" ? 0.5 : 0.4);
  };
  const addPicture = async () => {
    const path = await open({
      filters: [{ name: "Pictures", extensions: ["png", "jpg", "jpeg"] }],
    });
    if (typeof path !== "string") return;
    try {
      add({ kind: "image", width: 0.25, height: 0.25 }, await addFile(project.id, path, "picture"));
    } catch (error) {
      toast.error(String(error));
    }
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
          {chosen.kind === "text" && (
            <Choice
              label="Style"
              value={chosen.style}
              options={[
                { value: "box", label: "Box" },
                { value: "outline", label: "Outline" },
                { value: "plain", label: "Plain" },
              ]}
              onChange={(style) => update({ style })}
            />
          )}
          {["text", "image"].includes(chosen.kind) && (
            <Choice
              label="Appears with"
              value={chosen.animation}
              options={[
                { value: "fade", label: "Fade" },
                { value: "pop", label: "Pop" },
                { value: "slide", label: "Slide" },
                ...(chosen.kind === "text" ? [{ value: "type", label: "Typing" }] : []),
              ]}
              onChange={(animation) => update({ animation })}
            />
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
          <Button variant="outline" size="sm" className="col-span-2" onClick={() => void addPicture()}>
            <ImagePlus /> Picture or logo
          </Button>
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

function TranslateSection({ project, edit }: InspectorProps) {
  const task = useTask("translate");
  const [to, setTo] = useState("es");
  const [from, setFrom] = useState("");
  const [voice, setVoice] = useState("woman1");
  const name = LANGUAGES.find(({ code }) => code === to)?.name;
  const spoken = edit.captions.cues.length > 0 || edit.voiceover.some((line) => line.text.trim());
  const ready = spoken || edit.overlays.some((overlay) => overlay.kind === "text");

  const make = () =>
    task.run(async () => {
      await setEdit(project.id, edit);
      const id = await translateProject(project.id, { to, from: from || null, voice: voice || null });
      await openEditor(id);
    });

  return (
    <Section title="Translate">
      <p className="text-[12px] text-muted-foreground">
        Makes a copy in another language: speech, captions and text callouts. This project stays as it is.
      </p>
      <label className="text-[12px] text-muted-foreground">
        Into
        <select className={cn(selectClass, "mt-1.5 text-foreground")} value={to} onChange={(event) => setTo(event.target.value)}>
          {LANGUAGES.filter(({ into }) => into).map(({ code, name }) => (
            <option key={code} value={code}>{name}</option>
          ))}
        </select>
      </label>
      <label className="text-[12px] text-muted-foreground">
        From
        <select className={cn(selectClass, "mt-1.5 text-foreground")} value={from} onChange={(event) => setFrom(event.target.value)}>
          <option value="">Detect automatically</option>
          {LANGUAGES.map(({ code, name }) => (
            <option key={code} value={code}>{name}</option>
          ))}
        </select>
      </label>
      <label className="text-[12px] text-muted-foreground">
        Voice
        <select className={cn(selectClass, "mt-1.5 text-foreground")} value={voice} onChange={(event) => setVoice(event.target.value)}>
          <option value="">Keep the sound, translate only text</option>
          {VOICES_ALL.map(([id, label]) => (
            <option key={id} value={id}>{label}</option>
          ))}
        </select>
      </label>
      {task.bar ?? (
        <Button size="sm" disabled={!ready} onClick={() => void make()}>
          <Languages /> Make a copy in {name}
        </Button>
      )}
      {!spoken && (
        <p className="text-[11px] text-amber-400">
          {project.hasSound
            ? "To translate what you say, first write captions under Captions."
            : "To translate speech, first add a voiceover under Sound."}
        </p>
      )}
      <p className="text-[11px] text-muted-foreground">
        Translated and spoken on this computer. The first time downloads up to 650 MB. Check the translation before you
        share it, and tell viewers that the voice is a computer's; its terms ask for that.
      </p>
    </Section>
  );
}

function SmartPanel(props: InspectorProps) {
  const { project, edit, change } = props;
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
      <TranslateSection {...props} />
    </>
  );
}
