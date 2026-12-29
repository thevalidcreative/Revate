import { useState } from "react";
import { toast } from "sonner";

import { Button } from "@/components/ui/button";
import { cancelTask, useAppEvent } from "@/lib/tauri";

/** Progress of a long assistant job, with a way to stop it. */
export function useTask(name: string) {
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
