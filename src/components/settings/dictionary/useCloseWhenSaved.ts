import { useEffect, useRef } from "react";

/**
 * For a dialog's Save: closes it once the draft is saved. A failed save leaves
 * it open with what was typed, and so does typing done while saving. Nothing
 * more is sent while a save is on its way, so one entry is not added twice.
 */
export const useCloseWhenSaved = (draft: unknown, close: () => void) => {
  const latest = useRef("");
  latest.current = JSON.stringify(draft);
  const inFlight = useRef(false);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  return async (save: () => Promise<boolean>) => {
    if (inFlight.current) return;
    inFlight.current = true;
    const sent = latest.current;
    try {
      const saved = await save();
      if (saved && mounted.current && latest.current === sent) close();
    } finally {
      inFlight.current = false;
    }
  };
};
