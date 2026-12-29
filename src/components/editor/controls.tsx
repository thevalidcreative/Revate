import type { ReactNode } from "react";

import { Switch } from "@/components/ui/switch";
import { cn } from "@/lib/utils";

/** A titled group of settings. */
export function Section({
  title,
  action,
  children,
}: {
  title: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  return (
    <section className="flex flex-col gap-3.5 border-b border-border px-4 py-4 last:border-b-0">
      <div className="flex min-h-5 items-center justify-between">
        <h2 className="text-[12px] font-semibold">{title}</h2>
        {action}
      </div>
      {children}
    </section>
  );
}

export function Slider({
  label,
  value,
  min = 0,
  max = 1,
  step = 0.01,
  format = (v) => `${Math.round(v * 100)}%`,
  disabled,
  onChange,
}: {
  label: string;
  value: number;
  min?: number;
  max?: number;
  step?: number;
  format?: (value: number) => string;
  disabled?: boolean;
  onChange: (value: number) => void;
}) {
  return (
    <label className={cn("block", disabled && "opacity-40")}>
      <span className="flex justify-between text-[12px]">
        <span className="text-muted-foreground">{label}</span>
        <span className="tabular-nums">{format(value)}</span>
      </span>
      <input
        type="range"
        className="mt-1.5 h-4 w-full cursor-pointer accent-[#8B5CF6]"
        min={min}
        max={max}
        step={step}
        value={value}
        disabled={disabled}
        onChange={(event) => onChange(Number(event.target.value))}
      />
    </label>
  );
}

export function Toggle({
  label,
  hint,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  hint?: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <label
      className={cn(
        "flex items-center justify-between gap-3 text-[12px]",
        disabled && "opacity-40",
      )}
    >
      <span>
        {label}
        {hint && (
          <span className="mt-0.5 block text-[11px] text-muted-foreground">
            {hint}
          </span>
        )}
      </span>
      <Switch
        size="sm"
        checked={checked}
        disabled={disabled}
        onCheckedChange={onChange}
      />
    </label>
  );
}

/** Pick one of a few options. */
export function Choice<T extends string | number>({
  label,
  value,
  options,
  columns,
  onChange,
}: {
  label?: string;
  value: T;
  options: { value: T; label: ReactNode; title?: string }[];
  /** Lay many options out in even rows. */
  columns?: number;
  onChange: (value: T) => void;
}) {
  return (
    <div role="radiogroup" aria-label={label}>
      {label && (
        <p className="mb-1.5 text-[12px] text-muted-foreground">{label}</p>
      )}
      <div
        className={cn("gap-1 rounded-lg bg-secondary/60 p-0.5", columns ? "grid" : "flex flex-wrap")}
        style={columns ? { gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))` } : undefined}
      >
        {options.map((option) => (
          <button
            key={option.value}
            type="button"
            role="radio"
            aria-checked={value === option.value}
            title={option.title}
            onClick={() => onChange(option.value)}
            className={cn(
              "flex h-7 min-w-9 flex-1 items-center justify-center rounded-md px-2 text-[11px] font-medium whitespace-nowrap transition-colors",
              "focus-visible:ring-2 focus-visible:ring-ring focus-visible:outline-none",
              value === option.value
                ? "bg-background text-foreground shadow-sm"
                : "text-muted-foreground hover:text-foreground",
            )}
          >
            {option.label}
          </button>
        ))}
      </div>
    </div>
  );
}

export function Color({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string;
  onChange: (value: string) => void;
}) {
  return (
    <label className="flex items-center justify-between text-[12px]">
      <span className="text-muted-foreground">{label}</span>
      <input
        type="color"
        value={value}
        onChange={(event) => onChange(event.target.value)}
        className="h-7 w-12 cursor-pointer rounded-md border border-border bg-transparent p-0.5"
      />
    </label>
  );
}

export const fieldClass =
  "w-full rounded-lg border border-input bg-transparent px-2.5 py-1.5 text-[12px] outline-none focus-visible:border-ring focus-visible:ring-2 focus-visible:ring-ring/50";

/** Dropdowns draw their own arrow: the system one ignores the dark theme on Linux. */
export const selectClass = cn(
  fieldClass,
  "appearance-none truncate bg-background bg-[url('data:image/svg+xml,%3Csvg%20xmlns=%22http://www.w3.org/2000/svg%22%20fill=%22none%22%20stroke=%22%23999%22%20stroke-width=%222%22%20viewBox=%220%200%2024%2024%22%3E%3Cpath%20d=%22m6%209%206%206%206-6%22/%3E%3C/svg%3E')] bg-[length:14px] bg-[position:right_8px_center] bg-no-repeat pr-7 disabled:opacity-50",
);
