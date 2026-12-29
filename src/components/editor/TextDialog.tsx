import { useEffect, useRef, useState } from "react";
import { Copy, X } from "lucide-react";
import { toast } from "sonner";

import { fieldClass } from "@/components/editor/controls";
import { Button } from "@/components/ui/button";
import { useTask } from "@/hooks/useTask";
import { cancelTask, readText } from "@/lib/tauri";
import { cn } from "@/lib/utils";
import type { Edit } from "@/types/app";

/** Reads the text in the picture shown at `time`, ready to copy. */
export function TextDialog({
  id,
  edit,
  time,
  onClose,
}: {
  id: string;
  edit: Edit;
  time: number;
  onClose: () => void;
}) {
  const [text, setText] = useState<string | null>(null);
  const task = useTask("text");
  const field = useRef<HTMLTextAreaElement>(null);
  const started = useRef(false);

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void task.run(async () => setText(await readText(id, edit, time)));
  });
  useEffect(() => {
    field.current?.select();
  }, [text === null]);

  const close = () => {
    if (task.busy) void cancelTask();
    onClose();
  };
  const copy = async () => {
    const element = field.current;
    if (!element) return;
    // Part of the text, if that is what is selected.
    const part = element.value.slice(element.selectionStart, element.selectionEnd) || element.value;
    try {
      await navigator.clipboard.writeText(part);
    } catch {
      if (element.selectionStart === element.selectionEnd) element.select();
      if (!document.execCommand("copy")) {
        toast.error("The text could not be copied. Select it and press Ctrl+C.");
        return;
      }
    }
    toast.success("Text copied");
    onClose();
  };

  return (
    <div
      // Takes the focus when its background is clicked, so Escape keeps working.
      tabIndex={-1}
      className="fixed inset-0 z-40 grid place-items-center bg-black/60 p-6 outline-none"
      onKeyDown={(event) => {
        event.stopPropagation();
        if (event.key === "Escape") close();
      }}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label="Text in this picture"
        className="flex w-full max-w-[520px] flex-col gap-4 rounded-2xl border border-border bg-card p-5"
      >
        <div className="flex items-center justify-between">
          <h2 className="text-[15px] font-semibold">Text in this picture</h2>
          <Button autoFocus variant="ghost" size="icon-sm" aria-label="Close" onClick={close}>
            <X />
          </Button>
        </div>
        {task.bar}
        {text === "" && (
          <p className="text-[12px] text-muted-foreground">No text was found in this picture.</p>
        )}
        {text && (
          <>
            <textarea
              ref={field}
              aria-label="Text found"
              className={cn(fieldClass, "h-72 resize-y leading-relaxed")}
              value={text}
              onChange={(event) => setText(event.target.value)}
            />
            <div className="flex items-center justify-between gap-4">
              <p className="text-[11px] text-muted-foreground">
                Read on this computer. Check it, since letters can be mistaken.
              </p>
              <Button size="sm" onClick={() => void copy()}>
                <Copy /> Copy
              </Button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
