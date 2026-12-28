import { useCallback, useEffect, useState } from "react";

import { getSettings, saveSettings } from "@/lib/tauri";
import type { Settings, SettingsPage } from "@/types/app";

/** The app's settings; `save` rejects with the reason when it cannot. */
export function useSettings() {
  const [page, setPage] = useState<SettingsPage | null>(null);
  useEffect(() => {
    const load = () => void getSettings().then(setPage).catch(console.error);
    load();
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, []);
  const save = useCallback(async (settings: Settings) => setPage(await saveSettings(settings)), []);
  return { page, save };
}
