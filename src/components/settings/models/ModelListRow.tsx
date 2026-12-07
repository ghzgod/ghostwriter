import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { GradeTip, SpeedTip } from "@/components/shared/modelTable/columns";
import { languageName } from "@/lib/constants/languages";
import { formatModelSize } from "@/lib/utils/format";
import { useModelStore } from "@/stores/modelStore";
import { useModelsLocked } from "@/stores/transcriptionJobsStore";
import type { Grading } from "@/lib/models/grading";
import { ModelRow } from "./ModelRow";
import { revealModel } from "./revealModel";
import {
  cancelDownload,
  pickModel,
  usePlace,
  type Entry,
} from "./modelEntries";

/** The longest description that fits the sub-line at the narrowest window. */
const MAX_DESCRIPTION = 34;

/** The catalog description's first clause; none when even that is too long. */
const shortDescription = (text: string): string => {
  const first = text.split(/[.;:]|\s[-\u2013]\s/)[0].trim();
  return first.length <= MAX_DESCRIPTION ? first : "";
};

/** One row of the Models page: the shared model row, fed from the model list. */
export const ModelListRow: React.FC<{ entry: Entry; grading: Grading }> = ({
  entry,
  grading,
}) => {
  const { t, i18n } = useTranslation();
  const place = usePlace(entry.id);
  const locked = useModelsLocked();
  // Bytes done over bytes total, so a resumed download starts where it was.
  const percent = useModelStore((s) => {
    const p = s.downloadProgress[entry.id];
    if (!p) return 0;
    const pct = p.total > 0 ? (p.downloaded / p.total) * 100 : p.percentage;
    return Math.max(0, Math.min(100, pct));
  });
  const failed = useModelStore((s) => s.failedDownloads[entry.id]);
  // Pressed while locked: this row says why nothing happened.
  const [told, setTold] = useState(false);

  useEffect(() => {
    if (!locked) setTold(false);
  }, [locked]);

  const onDisk = place === "active" || place === "ready" || place === "loading";
  const on = place === "active";
  const deletable = onDisk && !(locked && on);
  const inert = locked && place === "ready";
  const size = formatModelSize(entry.sizeMb);
  const unsupported = grading.missing(entry.model).length > 0;

  // First match wins: its pick role, live preview, then how many languages.
  const role = grading.roleOf(entry.model);
  const descriptor = role
    ? t(`settings.models.descriptor.${role}`, {
        language: languageName(grading.langs[0] ?? "en", i18n.language),
      })
    : entry.streaming
      ? t("settings.models.descriptor.live")
      : entry.languages.length > 1
        ? t("settings.models.descriptor.languages", {
            n: entry.languages.length,
          })
        : "";
  const detail =
    entry.kind === "custom"
      ? t("modelTable.customLine")
      : entry.kind === "legacy"
        ? t("modelTable.legacyLine")
        : descriptor || shortDescription(entry.description);
  // A sentence that already ends in a full stop takes the size after a space.
  const base = [detail, entry.sizeMb > 0 ? size : ""]
    .filter(Boolean)
    .join(/[.!?。！？]$/.test(detail) ? " " : ", ");

  let sub: string = base;
  let subFail = false;
  if ((locked && on) || (told && inert)) {
    sub = t("modelSelector.lockedWhileTranscribing");
  } else if (place === "loading") {
    sub = t("settings.models.loading");
  } else if (place === "checking") {
    sub = t("onboarding.download.checking");
  } else if (failed && place === "remote") {
    sub = t("settings.models.downloadFailed");
    subFail = true;
  }

  const makeDefault = () => {
    if (inert) {
      setTold(true);
      return;
    }
    pickModel(entry.id);
  };

  const filename = useModelStore(
    (s) => s.models.find((m) => m.id === entry.id)?.filename,
  );

  return (
    <ModelRow
      id={entry.id}
      name={entry.name}
      sub={sub}
      subFail={subFail}
      askText={t(
        on ? "settings.models.deleteAskActive" : "settings.models.deleteAsk",
        { name: entry.name, size },
      )}
      place={place}
      percent={percent}
      failed={!!failed}
      accuracy={grading.overallAccuracy(entry.model)}
      speed={grading.speed(entry.model)}
      unsupported={unsupported}
      wrapAccuracy={(cell) => (
        <GradeTip grading={grading} model={entry.model} langs={grading.langs}>
          {cell}
        </GradeTip>
      )}
      wrapSpeed={(cell) => (
        <SpeedTip
          grading={grading}
          model={entry.model}
          streaming={entry.streaming}
          className="flex-none"
        >
          {cell}
        </SpeedTip>
      )}
      wrapUnrated={(cell) => (
        <GradeTip grading={grading} model={entry.model} langs={grading.langs}>
          {cell}
        </GradeTip>
      )}
      useBlocked={inert}
      canDelete={deletable}
      onUse={makeDefault}
      onDownload={() => pickModel(entry.id)}
      onCancel={() => cancelDownload(entry.id)}
      onDelete={() => void useModelStore.getState().deleteModel(entry.id)}
      onReveal={() => void revealModel("models", filename)}
    />
  );
};
