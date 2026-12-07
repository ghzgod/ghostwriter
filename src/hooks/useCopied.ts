import { useCallback, useEffect, useRef, useState } from "react";

/** A "Copied" flag that lights for `ms` after `flash()`, and clears its timer on unmount. */
export const useCopied = (ms = 2000) => {
  const [copied, setCopied] = useState(false);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  useEffect(() => () => clearTimeout(timer.current), []);

  const flash = useCallback(() => {
    clearTimeout(timer.current);
    setCopied(true);
    timer.current = setTimeout(() => setCopied(false), ms);
  }, [ms]);

  return [copied, flash] as const;
};
