import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import { useRetentionChange } from "./useRetentionChange";
import { HistoryRetention as Retention } from "@/bindings";

interface HistoryRetentionProps {
  grouped?: boolean;
}

/**
 * The retention choices, in the order they are offered. Shared by every
 * retention dropdown; `off` is how the caller words "save nothing".
 */
export const useRetentionOptions = (
  off: string,
): { value: Retention; label: string }[] => {
  const { t } = useTranslation();
  const last = (count: number) =>
    t("settings.debug.historyRetention.last", { count });
  return [
    { value: "last_5", label: last(5) },
    { value: "last_25", label: last(25) },
    { value: "last_100", label: last(100) },
    { value: "last_500", label: last(500) },
    { value: "day_1", label: t("settings.debug.historyRetention.day1") },
    { value: "week_1", label: t("settings.debug.historyRetention.week1") },
    { value: "weeks_2", label: t("settings.debug.historyRetention.weeks2") },
    { value: "month_1", label: t("settings.debug.historyRetention.month1") },
    { value: "months_3", label: t("settings.debug.historyRetention.months3") },
    { value: "year_1", label: t("settings.debug.historyRetention.year1") },
    { value: "forever", label: t("settings.debug.historyRetention.forever") },
    { value: "off", label: off },
  ];
};

/** One choice: keep the last N, keep for a time, keep forever, or save nothing. */
export const HistoryRetention: React.FC<HistoryRetentionProps> = React.memo(
  ({ grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, isUpdating } = useSettings();
    const { change, dialog } = useRetentionChange("history");

    const selected = getSetting("history_retention") ?? "month_1";

    const options = useRetentionOptions(
      t("settings.debug.historyRetention.off"),
    );

    return (
      <SettingContainer
        title={t("settings.debug.historyRetention.title")}
        description={t("settings.debug.historyRetention.description")}
        grouped={grouped}
      >
        <Dropdown
          options={options}
          selectedValue={selected}
          onSelect={(value) => void change(value as Retention)}
          placeholder={t("settings.debug.historyRetention.placeholder")}
          disabled={isUpdating("history_retention")}
        />
        {dialog}
      </SettingContainer>
    );
  },
);

HistoryRetention.displayName = "HistoryRetention";
