import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";

type UpdateChecksModeValue = "automatic" | "manual" | "never";

export const UpdateChecksMode: React.FC<SettingRowProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating, updateChecksLocked } =
      useSettings();

    const enabled = getSetting("update_checks_enabled") ?? true;
    const automatic = getSetting("update_checks_automatic") ?? true;

    const selected: UpdateChecksModeValue =
      updateChecksLocked || !enabled
        ? "never"
        : automatic
          ? "automatic"
          : "manual";

    const options = [
      {
        value: "automatic",
        label: t("settings.debug.updateChecks.automatic"),
      },
      { value: "manual", label: t("settings.debug.updateChecks.manual") },
      { value: "never", label: t("settings.debug.updateChecks.never") },
    ];

    const choose = (value: string) => {
      if (value === "never") {
        if (enabled) void updateSetting("update_checks_enabled", false);
        return;
      }
      const wantAutomatic = value === "automatic";
      // The mode first, so turning checks on from Never to Manual never
      // passes through Automatic and runs a check.
      if (automatic !== wantAutomatic) {
        void updateSetting("update_checks_automatic", wantAutomatic);
      }
      if (!enabled) void updateSetting("update_checks_enabled", true);
    };

    return (
      <SettingContainer
        settingKeys={["update_checks_enabled", "update_checks_automatic"]}
        title={t("settings.debug.updateChecks.title")}
        description={
          updateChecksLocked
            ? t("settings.debug.updateChecks.lockedDescription")
            : t("settings.debug.updateChecks.description")
        }
        descriptionMode={descriptionMode}
        grouped={grouped}
        tooltipPosition="bottom"
      >
        <Dropdown
          options={options}
          selectedValue={selected}
          onSelect={choose}
          disabled={
            updateChecksLocked !== false ||
            isUpdating("update_checks_enabled") ||
            isUpdating("update_checks_automatic")
          }
        />
      </SettingContainer>
    );
  },
);

UpdateChecksMode.displayName = "UpdateChecksMode";
