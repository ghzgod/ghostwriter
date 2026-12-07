import React, { useContext } from "react";
import { useTranslation } from "react-i18next";
import { RowsOffContext } from "@/components/ui/SettingsGroup";
import { formatBytes } from "@/lib/utils/format";
import type { CleanupModelInfo } from "@/bindings";
import { ModelRow } from "../models/ModelRow";
import { revealModel } from "../models/revealModel";
import type { Place } from "../models/modelEntries";
import { cleanupScores } from "./cleanupScores";

interface Props {
  model: CleanupModelInfo;
  /** Percent while a download runs, else undefined. */
  percent?: number;
  checking: boolean;
  onDownload: () => void;
  onCancel: () => void;
  onDelete: () => void;
  onMakeDefault: () => void;
}

/** One cleanup model: the shared model row, fed from the Ghost Edit model list. */
export const CleanupModelRow: React.FC<Props> = ({
  model,
  percent,
  checking,
  onDownload,
  onCancel,
  onDelete,
  onMakeDefault,
}) => {
  const { t } = useTranslation();
  const off = useContext(RowsOffContext);

  const size = formatBytes(model.size);
  const scores = cleanupScores(model);
  const downloading = model.downloading || percent !== undefined || checking;
  const pct = Math.round(percent ?? model.partial_progress ?? 0);
  const failed = !downloading && !model.downloaded && !!model.error;

  let sub: string = size;
  if (failed) {
    sub = t("settings.cleanup.models.downloadFailed");
  } else if (!downloading && !model.downloaded && model.partial_progress) {
    sub = t("settings.cleanup.models.partial", { percent: pct, size });
  }

  let place: Place = "remote";
  if (downloading) place = checking ? "checking" : "downloading";
  else if (model.downloaded) place = model.in_use ? "active" : "ready";

  const tip = model.custom
    ? { accuracy: t("hfLink.noScores"), speed: t("hfLink.noScores") }
    : {
        accuracy: t("settings.cleanup.models.accuracyTip", {
          percent: model.accuracy_error_pct,
        }),
        speed: t("settings.cleanup.models.speedTip", {
          seconds: (model.ms_30_words / 1000).toFixed(1),
        }),
      };

  return (
    <ModelRow
      id={model.id}
      name={model.name}
      sub={sub}
      subFail={failed}
      askText={t("settings.models.deleteAsk", { name: model.name, size })}
      place={place}
      percent={pct}
      failed={failed}
      accuracy={model.custom ? null : scores.accuracy}
      speed={model.custom ? null : scores.speed}
      wrapAccuracy={(cell) => <span title={tip.accuracy}>{cell}</span>}
      wrapSpeed={(cell) => <span title={tip.speed}>{cell}</span>}
      wrapUnrated={(cell) => <span title={tip.accuracy}>{cell}</span>}
      disabled={off && !downloading}
      dim={off && downloading}
      canDelete={!model.in_use}
      onUse={onMakeDefault}
      onDownload={onDownload}
      onCancel={onCancel}
      onDelete={onDelete}
      onReveal={() => void revealModel("cleanup-models")}
    />
  );
};
