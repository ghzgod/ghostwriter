import React, { useState } from "react";
import { useTranslation } from "react-i18next";
import {
  commands,
  type HistoryRetention,
  type RetentionImpact,
  type RetentionKind,
} from "@/bindings";
import { useSettings } from "@/hooks/useSettings";
import { notify } from "@/stores/noticeStore";
import { ConfirmDialog } from "../ui/ConfirmDialog";

interface Pending {
  retention: HistoryRetention;
  impact: RetentionImpact;
}

/**
 * Changes how long dictations or recordings are kept. A choice that would
 * erase something says what first; any other takes one click. Render `dialog`
 * beside the control.
 */
export function useRetentionChange(kind: RetentionKind): {
  change: (retention: HistoryRetention) => Promise<void>;
  dialog: React.ReactNode;
} {
  const { t } = useTranslation();
  const { updateSetting } = useSettings();
  const [pending, setPending] = useState<Pending | null>(null);

  // `agreed` is what the open dialog listed. If more would go by now, such as
  // after a new dictation, it asks again with the new count.
  const request = async (
    retention: HistoryRetention,
    agreed: RetentionImpact = { entries: 0, recordings: 0 },
  ) => {
    let impact: RetentionImpact;
    try {
      const result = await commands.previewRetention(kind, retention);
      if (result.status !== "ok") throw new Error(result.error);
      impact = result.data;
    } catch (error) {
      console.error("Failed to preview the retention change:", error);
      setPending(null);
      notify({ title: t("settings.history.retentionConfirm.failed") });
      return;
    }
    if (
      impact.entries > agreed.entries ||
      impact.recordings > agreed.recordings
    ) {
      setPending({ retention, impact });
      return;
    }
    setPending(null);
    await updateSetting(
      kind === "history" ? "history_retention" : "recording_retention",
      retention,
    );
  };

  const entries = pending?.impact.entries ?? 0;
  const recordings = pending?.impact.recordings ?? 0;
  const what = entries > 0 ? "entries" : "recordings";
  const count = entries || recordings;
  const text = (part: string) =>
    t(`settings.history.retentionConfirm.${what}${part}`, { count });

  return {
    change: (retention) => request(retention),
    dialog: (
      <ConfirmDialog
        open={pending !== null}
        title={text("Title")}
        confirmLabel={text("Confirm")}
        onCancel={() => setPending(null)}
        onConfirm={() =>
          pending && void request(pending.retention, pending.impact)
        }
      >
        <p className="text-sm text-text2">{text("Body")}</p>
        {entries > 0 && recordings > 0 && (
          <p className="mt-2 text-sm text-text2">
            {t("settings.history.retentionConfirm.recordingsToo", {
              count: recordings,
            })}
          </p>
        )}
      </ConfirmDialog>
    ),
  };
}
