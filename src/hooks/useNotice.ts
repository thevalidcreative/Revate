import { useEffect } from "react";
import { toast } from "sonner";

import { takeNotice, useAppEvent } from "@/lib/tauri";

/** Show what went wrong while no window was open to say so. */
export function useNotice() {
  const look = () =>
    void takeNotice()
      .then((notice) => notice && toast.error(notice, { duration: 15000 }))
      .catch(console.error);
  useEffect(look, []);
  useAppEvent("notice", look);
}
