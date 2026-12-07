import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import { HistoryRetention as Retention } from "@/bindings";
import { useRetentionOptions } from "./HistoryRetention";

/**
 * How long the audio of dictations is kept. The same choices as the text
 * above it; older audio is erased and its text stays. Off keeps audio in
 * memory only.
 */
export const RecordingRetention: React.FC<SettingRowProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const selected = getSetting("recording_retention") ?? "last_5";
    const options = useRetentionOptions(
      t("settings.history.recordingRetention.off"),
    );

    return (
      <SettingContainer
        title={t("settings.history.recordingRetention.title")}
        description={t("settings.history.recordingRetention.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <Dropdown
          options={options}
          selectedValue={selected}
          onSelect={(value) =>
            updateSetting("recording_retention", value as Retention)
          }
          placeholder={t("settings.debug.historyRetention.placeholder")}
          disabled={isUpdating("recording_retention")}
        />
      </SettingContainer>
    );
  },
);

RecordingRetention.displayName = "RecordingRetention";
