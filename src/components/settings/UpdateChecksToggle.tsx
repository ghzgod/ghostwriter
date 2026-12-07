import React from "react";
import type { SettingRowProps } from "@/components/ui/SettingContainer";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import { useSettings } from "../../hooks/useSettings";

export const UpdateChecksToggle: React.FC<SettingRowProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating, updateChecksLocked } =
    useSettings();
  const updateChecksEnabled = getSetting("update_checks_enabled") ?? true;

  return (
    <ToggleSwitch
      checked={updateChecksLocked ? false : updateChecksEnabled}
      onChange={(enabled) => updateSetting("update_checks_enabled", enabled)}
      isUpdating={isUpdating("update_checks_enabled")}
      disabled={updateChecksLocked !== false}
      label={t("settings.debug.updateChecks.label")}
      description={
        updateChecksLocked
          ? t("settings.debug.updateChecks.lockedDescription")
          : t("settings.debug.updateChecks.description")
      }
      descriptionMode={descriptionMode}
      grouped={grouped}
    />
  );
};
