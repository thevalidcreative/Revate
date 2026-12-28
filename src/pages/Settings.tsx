import { useEffect, useRef, useState } from "react";
import { X } from "lucide-react";
import { toast } from "sonner";

import { Section, Toggle } from "@/components/editor/controls";
import { AppShell } from "@/components/Layout/AppShell";
import { Toaster } from "@/components/ui/sonner";
import { useNotice } from "@/hooks/useNotice";
import { useSettings } from "@/hooks/useSettings";
import { shortcutFrom, showKeys } from "@/lib/keys";
import { isMac, pauseShortcuts, systemCheck } from "@/lib/tauri";
import { cn } from "@/lib/utils";
import type { Action, Settings as AppSettings, SystemCheck } from "@/types/app";

const SHORTCUTS: [Action, string][] = [
  ["record", "Start or stop recording"],
  ["picture", "Take a screenshot"],
  ["pause", "Pause or resume"],
  ["mark", "Mark this moment"],
  ["draw", "Draw on the screen"],
];
const EDITOR_KEYS: [string, string][] = [
  ["Play or pause", "Space"],
  ["Split the clip", "S"],
  ["Add a zoom", "Z"],
  ["Delete the selection", "Delete"],
  ["Step one frame, or a second with Shift", "← →"],
];

function Keys({ rows }: { rows: [string, string][] }) {
  return (
    <dl className="grid grid-cols-[1fr_auto] gap-y-2 text-[12px]">
      {rows.map(([label, keys]) => (
        <div key={label} className="contents">
          <dt className="text-muted-foreground">{label}</dt>
          <dd>{keys}</dd>
        </div>
      ))}
    </dl>
  );
}

/** One shortcut: click it, then press the new keys. */
function ShortcutRow({
  label,
  keys,
  taken,
  onChange,
}: {
  label: string;
  keys: string;
  taken: boolean;
  onChange: (keys: string) => void;
}) {
  const [waiting, setWaiting] = useState(false);
  const change = useRef(onChange);
  change.current = onChange;
  useEffect(() => {
    if (!waiting) return;
    // The current keys would start a recording instead of arriving here.
    void pauseShortcuts(true).catch(console.error);
    let done = false;
    const onKey = (event: KeyboardEvent) => {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === "Escape") return setWaiting(false);
      const next = shortcutFrom(event);
      if (!next) return;
      done = true;
      setWaiting(false);
      change.current(next);
    };
    const stop = () => setWaiting(false);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", stop);
    return () => {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", stop);
      // Saving takes the keys again by itself.
      if (!done) void pauseShortcuts(false).catch(console.error);
    };
  }, [waiting]);
  return (
    <div className="flex min-h-7 items-center gap-1.5 text-[12px]">
      <span className="flex-1 text-muted-foreground">
        {label}
        {taken && <span className="block text-amber-400">Another app uses these keys, so choose others.</span>}
      </span>
      <button
        type="button"
        aria-label={`${label}: ${keys ? showKeys(keys) : "no shortcut"}. Change`}
        className={cn(
          "min-w-32 rounded-md border border-border px-2.5 py-1 text-center transition-colors hover:bg-secondary focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
          waiting && "border-[#8B5CF6] bg-[#8B5CF6]/10",
          !keys && !waiting && "text-muted-foreground",
        )}
        onClick={() => setWaiting(!waiting)}
      >
        {waiting ? "Press keys…" : keys ? showKeys(keys) : "None"}
      </button>
      <button
        type="button"
        aria-label={`Remove the shortcut for ${label.toLowerCase()}`}
        title="Remove"
        className={cn("grid size-6 place-items-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none", !keys && "invisible")}
        onClick={() => onChange("")}
      >
        <X className="size-3.5" />
      </button>
    </div>
  );
}

export default function Settings() {
  const { page, save } = useSettings();
  useNotice();
  const settings = page?.settings;
  const update = (next: Partial<AppSettings>) => {
    if (!settings) return;
    save({ ...settings, ...next }).catch((error) => {
      toast.error(String(error));
      // The old keys were let go while waiting for new ones.
      void pauseShortcuts(false).catch(console.error);
    });
  };
  const [check, setCheck] = useState<SystemCheck | null>(null);
  useEffect(() => {
    systemCheck().then(setCheck).catch(console.error);
  }, []);
  return (
    <AppShell>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-xl py-2">
          <Section title="From any app">
            {settings &&
              (page.shortcutsWork ? (
                <>
                  <div className="flex flex-col gap-1">
                    {SHORTCUTS.map(([action, label]) => (
                      <ShortcutRow
                        key={action}
                        label={label}
                        keys={settings.shortcuts[action]}
                        taken={page.taken.includes(action)}
                        onChange={(keys) => update({ shortcuts: { ...settings.shortcuts, [action]: keys } })}
                      />
                    ))}
                  </div>
                  <p className="mt-2.5 text-[12px] leading-relaxed text-muted-foreground">
                    Recording starts at once, with what you last chose in the recorder. Pause, mark
                    and draw only take their keys while recording.
                  </p>
                </>
              ) : (
                <p className="text-[12px] leading-relaxed text-muted-foreground">
                  This desktop does not let apps listen for shortcuts. In its keyboard settings, add
                  shortcuts that run <code className="select-text">revate record</code>,{" "}
                  <code className="select-text">revate screenshot</code>,{" "}
                  <code className="select-text">revate pause</code> or{" "}
                  <code className="select-text">revate mark</code>.
                </p>
              ))}
          </Section>
          <Section title="Tray">
            {settings && (
              <>
                <Toggle
                  label="Keep running when I close the window"
                  checked={settings.keepRunning && page.tray}
                  disabled={!page.tray}
                  onChange={(keepRunning) => update({ keepRunning })}
                />
                <p className="mt-1.5 text-[12px] leading-relaxed text-muted-foreground">
                  {page.tray
                    ? "Revate stays in the tray, ready to record. Quit it from the menu there."
                    : "This desktop has no tray, so Revate closes with its last window."}
                </p>
              </>
            )}
          </Section>
          <Section title="In the editor">
            <Keys rows={EDITOR_KEYS} />
          </Section>
          <Section title="Privacy">
            <p className="text-[12px] leading-relaxed text-muted-foreground">
              Recordings, captions and scans stay on this computer. Revate only goes online to
              download a caption or text-reading model the first time you use it. It notes when
              you typed, but never which letters.
            </p>
          </Section>
          {isMac && (
            <Section title="Permissions">
              <p className="text-[12px] leading-relaxed text-muted-foreground">
                In System Settings → Privacy &amp; Security, allow Revate under Screen Recording,
                Accessibility and Input Monitoring, plus Microphone and Camera if you use them.
                Then restart Revate.
              </p>
            </Section>
          )}
          <Section title="Status">
            <p className="text-[12px] text-muted-foreground">
              {!check
                ? "Checking…"
                : !check.ffmpeg
                  ? "FFmpeg was not found, so recording and exporting will not work."
                  : !check.clicks
                    ? "Everything Revate needs is installed. This desktop hides clicks from apps, so zooms follow where the pointer rests. To record clicks too, add your user to the “input” group and log in again. Every app you run can then read the mouse and keyboard."
                    : "Everything Revate needs is installed."}
            </p>
          </Section>
        </div>
      </div>
      <Toaster />
    </AppShell>
  );
}
