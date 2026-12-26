import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import { useRetentionChange } from "./useRetentionChange";
import { HistoryRetention as Retention } from "@/bindings";
import { useRetentionOptions } from "./HistoryRetention";

/**
 * How long the audio of dictations is kept. The same choices as the text
 * above it; older audio is erased and its text stays. Off keeps audio in
 * memory only.
 */
export const RecordingRetention: React.FC<SettingRowProps> = React.memo(
  ({ grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, isUpdating } = useSettings();
    const { change, dialog } = useRetentionChange("recording");

    const selected = getSetting("recording_retention") ?? "last_5";
    const options = useRetentionOptions(
      t("settings.history.recordingRetention.off"),
    );

    return (
      <SettingContainer
        title={t("settings.history.recordingRetention.title")}
        description={t(
          getSetting("history_retention") === "off"
            ? "settings.history.recordingRetention.descriptionHistoryOff"
            : "settings.history.recordingRetention.description",
        )}
        grouped={grouped}
      >
        <Dropdown
          options={options}
          selectedValue={selected}
          onSelect={(value) => void change(value as Retention)}
          placeholder={t("settings.debug.historyRetention.placeholder")}
          disabled={isUpdating("recording_retention")}
        />
        {dialog}
      </SettingContainer>
    );
  },
);

RecordingRetention.displayName = "RecordingRetention";
