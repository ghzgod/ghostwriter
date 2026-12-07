import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { commands, type CleanupModelInfo } from "@/bindings";
import { notify } from "@/stores/noticeStore";

interface Progress {
  model_id: string;
  downloaded: number;
  total: number;
  percentage: number;
}

const REFETCH = [
  "cleanup-models-updated",
  "cleanup-download-complete",
  "cleanup-download-cancelled",
  "cleanup-download-failed",
  "cleanup-model-deleted",
];

/** The built-in cleanup models, kept live from the backend's download events. */
export const useCleanupModels = () => {
  const [models, setModels] = useState<CleanupModelInfo[] | null>(null);
  const [progress, setProgress] = useState<Record<string, number>>({});
  const [checking, setChecking] = useState<Record<string, boolean>>({});

  const refetch = useCallback(async () => {
    try {
      setModels(await commands.getCleanupModels());
    } catch (e) {
      console.error("Failed to load cleanup models:", e);
      setModels((m) => m ?? []);
    }
  }, []);

  useEffect(() => {
    void refetch();
    const drop = (id: string) => {
      setProgress(({ [id]: _p, ...rest }) => rest);
      setChecking(({ [id]: _c, ...rest }) => rest);
    };
    const subs = [
      ...REFETCH.map((name) =>
        listen<unknown>(name, (e) => {
          if (typeof e.payload === "string") drop(e.payload);
          else if (e.payload && typeof e.payload === "object")
            drop((e.payload as { model_id?: string }).model_id ?? "");
          void refetch();
        }),
      ),
      listen<Progress>("cleanup-download-progress", (e) => {
        const p = e.payload;
        const pct = p.total > 0 ? (p.downloaded / p.total) * 100 : p.percentage;
        setProgress((s) => ({
          ...s,
          [p.model_id]: Math.max(0, Math.min(100, pct)),
        }));
      }),
      listen<string>("cleanup-verification-started", (e) =>
        setChecking((s) => ({ ...s, [e.payload]: true })),
      ),
      listen<string>("cleanup-verification-completed", (e) =>
        setChecking((s) => ({ ...s, [e.payload]: false })),
      ),
    ];
    return () => {
      subs.forEach((s) => void s.then((off) => off()));
    };
  }, [refetch]);

  const run = useCallback(
    async (
      p: Promise<{ status: string; error?: string }>,
      failedId?: string,
    ) => {
      const r = await p;
      if (r.status === "error") {
        if (failedId) setProgress(({ [failedId]: _p, ...rest }) => rest);
        if (r.error) notify({ title: r.error });
      }
      await refetch();
    },
    [refetch],
  );

  return {
    models,
    progress,
    checking,
    download: (id: string) => {
      // The row shows its bar at once; the backend's first progress event
      // (sent before the engine starts) takes over from here.
      setProgress((s) => ({ ...s, [id]: s[id] ?? 0 }));
      void run(commands.downloadCleanupModel(id), id);
    },
    cancel: (id: string) => void commands.cancelCleanupDownload(id),
    remove: (id: string) => void run(commands.deleteCleanupModel(id)),
    makeDefault: (id: string) => void run(commands.setCleanupModel(id)),
  };
};
