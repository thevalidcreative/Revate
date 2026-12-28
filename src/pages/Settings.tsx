import { useEffect, useState } from "react";

import { Section } from "@/components/editor/controls";
import { AppShell } from "@/components/Layout/AppShell";
import { isMac, systemCheck } from "@/lib/tauri";
import type { SystemCheck } from "@/types/app";

const SHORTCUTS: [string, string][] = [
  ["Stop recording", "Shift + 2"],
  ["Pause or resume", "Shift + 3"],
  ["Mark this moment", "Shift + 4"],
  ["Draw on the screen", "Shift + 5"],
];
const EDITOR_KEYS: [string, string][] = [
  ["Play or pause", "Space"],
  ["Split the clip", "S"],
  ["Add a zoom", "Z"],
  ["Delete the selection", "Delete"],
  ["Step one frame, or a second with Shift", "← →"],
];

function Keys({ rows, prefix = "" }: { rows: [string, string][]; prefix?: string }) {
  return (
    <dl className="grid grid-cols-[1fr_auto] gap-y-2 text-[12px]">
      {rows.map(([label, keys]) => (
        <div key={label} className="contents">
          <dt className="text-muted-foreground">{label}</dt>
          <dd>{prefix + keys}</dd>
        </div>
      ))}
    </dl>
  );
}

export default function Settings() {
  const [check, setCheck] = useState<SystemCheck | null>(null);
  useEffect(() => {
    systemCheck().then(setCheck).catch(console.error);
  }, []);
  return (
    <AppShell>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-xl py-2">
          <Section title="While recording, from any app">
            <Keys rows={SHORTCUTS} prefix="Ctrl + " />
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
    </AppShell>
  );
}
