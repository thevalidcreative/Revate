import { useCallback, useEffect, useRef, useState } from "react";
import { toast } from "sonner";

import { lookAtClicks, openProject, setEdit } from "@/lib/tauri";
import type { Edit, EditResult, ProjectData } from "@/types/app";

const HISTORY = 200;
/** Changes closer together than this undo as one, e.g. dragging a slider. */
const MERGE_MS = 500;
const PREVIEW_SIZE = 540;

/** The open project, its edit with undo, and saving. */
export function useEditor(id: string) {
  const [project, setProject] = useState<ProjectData | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [edit, setState] = useState<Edit | null>(null);
  const [result, setResult] = useState<EditResult | null>(null);
  /** Counts applied edits, so the preview knows when to redraw. */
  const [revision, setRevision] = useState(0);
  /** An edit shown in the preview but not saved, for the crop tool. */
  const [trial, setTrial] = useState<Edit | null>(null);

  const past = useRef<Edit[]>([]);
  const future = useRef<Edit[]>([]);
  const lastChange = useRef(0);
  const current = useRef<Edit | null>(null);

  useEffect(() => {
    let live = true;
    openProject(id, PREVIEW_SIZE)
      .then((data) => {
        if (!live) return;
        current.current = data.edit;
        setProject(data);
        setState(data.edit);
        data.notices.forEach((text) => toast.warning(text, { duration: 12000 }));
      })
      .catch((reason) => live && setError(String(reason)));
    return () => {
      live = false;
    };
  }, [id]);

  // Send only the newest edit, one at a time: dragging a slider produces far
  // more edits than can be applied.
  const wanted = useRef<{ edit: Edit; save: boolean } | null>(null);
  const sending = useRef(false);
  const flush = useCallback(async () => {
    if (sending.current) return;
    sending.current = true;
    while (wanted.current) {
      const next = wanted.current;
      wanted.current = null;
      try {
        setResult(await setEdit(id, next.edit, next.save));
        setRevision((n) => n + 1);
      } catch (reason) {
        toast.error(String(reason));
      }
    }
    sending.current = false;
  }, [id]);

  useEffect(() => {
    if (!edit) return;
    wanted.current = trial
      ? { edit: trial, save: false }
      : { edit, save: true };
    void flush();
  }, [edit, trial, flush]);

  // Automatic zooms get better once every click has been looked at. The editor
  // is usable meanwhile.
  const opened = project !== null;
  useEffect(() => {
    if (!opened) return;
    let live = true;
    lookAtClicks(id)
      .then((changed) => {
        if (!live || !changed || !current.current) return;
        wanted.current ??= { edit: current.current, save: false };
        void flush();
      })
      .catch(console.error);
    return () => {
      live = false;
    };
  }, [id, opened, flush]);

  const apply = useCallback((next: Edit) => {
    current.current = next;
    setState(next);
  }, []);

  /** Change the edit. The updater gets a copy it may modify freely. */
  const change = useCallback(
    (update: (draft: Edit) => void) => {
      const before = current.current;
      if (!before) return;
      const draft = structuredClone(before);
      update(draft);
      const now = Date.now();
      if (now - lastChange.current > MERGE_MS || past.current.length === 0) {
        past.current = [...past.current.slice(-HISTORY), before];
      }
      lastChange.current = now;
      future.current = [];
      apply(draft);
    },
    [apply],
  );

  const step = useCallback(
    (from: typeof past, to: typeof past) => {
      const target = from.current.pop();
      if (!target || !current.current) return;
      to.current.push(current.current);
      lastChange.current = 0;
      apply(target);
    },
    [apply],
  );
  const undo = useCallback(() => step(past, future), [step]);
  const redo = useCallback(() => step(future, past), [step]);

  return {
    project,
    error,
    edit,
    result,
    revision,
    change,
    undo,
    redo,
    canUndo: past.current.length > 0,
    canRedo: future.current.length > 0,
    setTrial,
  };
}

export type Change = ReturnType<typeof useEditor>["change"];
