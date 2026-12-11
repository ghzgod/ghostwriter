import React from "react";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import type { SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";

/**
 * Open at login. Opening at login also opens without a window, so the one
 * switch sets `start_hidden` to the same value.
 */
export const AutostartToggle: React.FC<SettingRowProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    return (
      <ToggleSwitch
        settingKeys={["autostart_enabled", "start_hidden"]}
        checked={getSetting("autostart_enabled") ?? false}
        onChange={(enabled) => {
          void updateSetting("autostart_enabled", enabled);
          void updateSetting("start_hidden", enabled);
        }}
        isUpdating={isUpdating("autostart_enabled")}
        label={t("settings.advanced.autostart.label")}
        description={t("settings.advanced.autostart.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
    );
  },
);

AutostartToggle.displayName = "AutostartToggle";
