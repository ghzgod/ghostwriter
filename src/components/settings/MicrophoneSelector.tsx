import React from "react";
import { useTranslation } from "react-i18next";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { DeviceDropdown } from "./DeviceDropdown";

/** The microphone list, as a dropdown: Settings' selector, and Try it's. */
export const MicrophoneDropdown: React.FC<{
  tone?: "brand" | "neutral";
  /** After a microphone is picked and saved. */
  onPicked?: () => void;
}> = ({ tone, onPicked }) => {
  const { t } = useTranslation();
  return (
    <DeviceDropdown
      settingKey="selected_microphone"
      kind="input"
      loadingLabel={t("settings.sound.microphone.loading")}
      placeholder={t("settings.sound.microphone.placeholder")}
      tone={tone}
      onPicked={onPicked}
    />
  );
};

export const MicrophoneSelector: React.FC<SettingRowProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();

    return (
      <SettingContainer
        settingKeys={["selected_microphone"]}
        title={t("settings.sound.microphone.input")}
        description={t("settings.sound.microphone.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <MicrophoneDropdown />
      </SettingContainer>
    );
  },
);
