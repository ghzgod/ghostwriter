import React, { useEffect, useRef, useState } from "react";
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
  changed: boolean;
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

  const revision = useRef(0);
  useEffect(
    () => () => {
      revision.current++;
    },
    [],
  );

  // Ignore previews superseded by another choice, Cancel, or leaving History.
  const request = async (
    retention: HistoryRetention,
    agreed?: RetentionImpact,
  ) => {
    const current = ++revision.current;
    let impact: RetentionImpact;
    try {
      const result = await commands.previewRetention(kind, retention);
      if (current !== revision.current) return;
      if (result.status !== "ok") throw new Error(result.error);
      impact = result.data;
    } catch (error) {
      if (current !== revision.current) return;
      console.error("Failed to preview the retention change:", error);
      setPending(null);
      notify({ title: t("settings.history.retentionConfirm.failed") });
      return;
    }
    if (
      (impact.entries > 0 || impact.recordings > 0) &&
      (!agreed ||
        agreed.selection !== impact.selection ||
        agreed.entries !== impact.entries ||
        agreed.recordings !== impact.recordings)
    ) {
      setPending({ retention, impact, changed: !!agreed });
      return;
    }
    setPending(null);
    await updateSetting(
      kind === "history" ? "history_retention" : "recording_retention",
      retention,
      impact.selection,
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
        key={pending?.impact.selection}
        open={pending !== null}
        title={text("Title")}
        confirmLabel={text("Confirm")}
        onCancel={() => {
          revision.current++;
          setPending(null);
        }}
        onConfirm={() =>
          pending && void request(pending.retention, pending.impact)
        }
      >
        {pending?.changed && (
          <p role="status" className="mb-2 text-sm text-warn">
            {t("settings.history.retentionConfirm.selectionChanged")}
          </p>
        )}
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
