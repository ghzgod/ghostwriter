import React from "react";
import { useTranslation } from "react-i18next";
import type { HistoryEntry } from "@/bindings";
import { finalText } from "./searchMatches";

/** The links under an entry's text. */
export const TEXT_LINK_CLASS =
  "cursor-pointer text-xs text-accent-text hover:underline hover:underline-offset-2";

/** Whether the entry's text was changed after transcription, so there is an original to show. */
export const hasOriginal = (entry: HistoryEntry) =>
  finalText(entry) !== entry.transcription_text;

interface OriginalToggleProps {
  showing: boolean;
  onToggle: () => void;
}

/** Switches an entry between its final text and the transcription. */
export const OriginalToggle: React.FC<OriginalToggleProps> = ({
  showing,
  onToggle,
}) => {
  const { t } = useTranslation();
  return (
    <button type="button" onClick={onToggle} className={TEXT_LINK_CLASS}>
      {showing
        ? t("settings.history.showFinal")
        : t("settings.history.showOriginal")}
    </button>
  );
};
