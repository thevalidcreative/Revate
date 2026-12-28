import { isMac } from "@/lib/tauri";

const NAMES: Record<string, string> = {
  Control: "Ctrl",
  Alt: isMac ? "Option" : "Alt",
  Super: isMac ? "Cmd" : navigator.userAgent.includes("Windows") ? "Win" : "Super",
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
  Comma: ",",
  Period: ".",
  Slash: "/",
  Semicolon: ";",
  Quote: "'",
  BracketLeft: "[",
  BracketRight: "]",
  Backslash: "\\",
  Minus: "-",
  Equal: "=",
  Backquote: "`",
  PageUp: "Page Up",
  PageDown: "Page Down",
  PrintScreen: "Print Screen",
};
const PLAIN = ["Space", "Enter", "Home", "End", "Insert", "Delete"];

/** `Control+Shift+Digit2` as people read it: `Ctrl + Shift + 2`. */
export const showKeys = (shortcut: string) =>
  shortcut
    .split("+")
    .map((key) => NAMES[key] ?? key.replace(/^(Key|Digit)/, ""))
    .join(" + ");

/** What was pressed, as a shortcut that works in any app; null if it cannot be one. */
export function shortcutFrom(event: KeyboardEvent): string | null {
  const { code } = event;
  const alone = /^F\d{1,2}$/.test(code) || code === "PrintScreen";
  const known = alone || /^(Key[A-Z]|Digit\d)$/.test(code) || code in NAMES || PLAIN.includes(code);
  // Without one of these it would take a letter away from typing.
  if (!known || !(alone || event.ctrlKey || event.altKey || event.metaKey)) return null;
  return [event.ctrlKey && "Control", event.altKey && "Alt", event.shiftKey && "Shift", event.metaKey && "Super", code]
    .filter(Boolean)
    .join("+");
}
