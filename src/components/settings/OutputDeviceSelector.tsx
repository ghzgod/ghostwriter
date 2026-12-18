import React from "react";
import { useTranslation } from "react-i18next";
import { SettingContainer } from "../ui/SettingContainer";
import { DeviceDropdown } from "./DeviceDropdown";

interface OutputDeviceSelectorProps {
  grouped?: boolean;
  disabled?: boolean;
}

export const OutputDeviceSelector: React.FC<OutputDeviceSelectorProps> =
  React.memo(({ grouped = false, disabled = false }) => {
    const { t } = useTranslation();
    return (
      <SettingContainer
        settingKeys={["selected_output_device"]}
        title={t("settings.sound.outputDevice.title")}
        description={t("settings.sound.outputDevice.description")}
        grouped={grouped}
        disabled={disabled}
      >
        <DeviceDropdown
          settingKey="selected_output_device"
          kind="output"
          loadingLabel={t("settings.sound.outputDevice.loading")}
          placeholder={t("settings.sound.outputDevice.placeholder")}
          disabled={disabled}
        />
      </SettingContainer>
    );
  });
