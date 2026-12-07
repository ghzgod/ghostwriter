import { useCallback } from "react";
import { useSettings } from "@/hooks/useSettings";
import { notify } from "@/stores/noticeStore";

type Result =
  | { status: "ok"; data: unknown }
  | { status: "error"; error: string };

/** Runs a settings command, tells the user if it failed, then reloads settings. */
export const useApply = () => {
  const { refreshSettings } = useSettings();
  return useCallback(
    async (p: Promise<Result>): Promise<boolean> => {
      const r = await p;
      if (r.status === "error") notify({ title: r.error });
      await refreshSettings();
      return r.status === "ok";
    },
    [refreshSettings],
  );
};
