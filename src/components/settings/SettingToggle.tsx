import React from "react";
import { useTranslation } from "react-i18next";
import { ToggleSwitch } from "../ui/ToggleSwitch";
import type { SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import type { AppSettings as Settings } from "@/bindings";

type BooleanSettingKey = {
  [K in keyof Settings]-?: NonNullable<Settings[K]> extends boolean ? K : never;
}[keyof Settings];

interface SettingToggleProps extends SettingRowProps {
  settingKey: BooleanSettingKey;
  labelKey: string;
  descKey: string;
  /** What the switch shows until the setting has loaded. */
  fallback?: boolean;
  tooltipPosition?: "top" | "bottom";
}

/** A switch row for one boolean setting. */
export const SettingToggle: React.FC<SettingToggleProps> = React.memo(
  ({
    settingKey,
    labelKey,
    descKey,
    fallback = false,
    tooltipPosition,
    descriptionMode = "tooltip",
    grouped = false,
  }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    return (
      <ToggleSwitch
        checked={(getSetting(settingKey) as boolean | undefined) ?? fallback}
        onChange={(enabled) => updateSetting(settingKey, enabled)}
        isUpdating={isUpdating(settingKey)}
        label={t(labelKey)}
        description={t(descKey)}
        descriptionMode={descriptionMode}
        grouped={grouped}
        tooltipPosition={tooltipPosition}
        settingKeys={[settingKey]}
      />
    );
  },
);

SettingToggle.displayName = "SettingToggle";
