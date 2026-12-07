import React from "react";
import { useTranslation } from "react-i18next";
import { InfoTooltip } from "@/components/ui/InfoTooltip";
import { ACTION_SLOT, SCORE_COL } from "./ModelRow";

/**
 * "Accuracy" and "Speed" once per card, each centred over the fixed-width
 * score column the rows draw it in, then a spacer as wide as the action slot. An info button after "Speed" explains how to read the scores.
 */
export const ScoreHeads: React.FC<{ note: string }> = ({ note }) => {
  const { t } = useTranslation();
  // One fixed column per score, text centred over its numbers.
  const head = `${SCORE_COL} flex-none whitespace-nowrap text-center text-[11px] text-text2`;
  return (
    <div className="flex items-center gap-2">
      <span data-score-head="accuracy" className={head}>
        {t("modelTable.accuracy")}
      </span>
      <span data-score-head="speed" className={head}>
        {t("modelTable.speed")}
      </span>
      {/* The info button starts the action slot, so "Speed" itself stays centred. */}
      <span className={`${ACTION_SLOT} flex flex-none items-center`}>
        <InfoTooltip text={note} placement="below" />
      </span>
    </div>
  );
};
