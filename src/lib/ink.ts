/** Colours for drawing while recording; keys 1 to 4 pick one. */
export const INKS = ["#FF3B5C", "#FACC15", "#22C55E", "#38BDF8"];
export const INK_NAMES = ["Red", "Yellow", "Green", "Blue"];
const KEY = "revate-ink";

export const savedInk = () => {
  const saved = localStorage.getItem(KEY);
  return saved && INKS.includes(saved) ? saved : INKS[0];
};
export const saveInk = (ink: string) => localStorage.setItem(KEY, ink);
