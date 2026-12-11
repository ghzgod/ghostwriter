import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import type { RestartRemoval as RestartRemovalValue } from "@/bindings";

export const RestartRemoval: React.FC<SettingRowProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const selected = (getSetting("restart_removal") ??
      "careful") as RestartRemovalValue;

    const options = [
      { value: "off", label: t("settings.advanced.restartRemoval.off") },
      {
        value: "careful",
        label: t("settings.advanced.restartRemoval.careful"),
      },
      {
        value: "thorough",
        label: t("settings.advanced.restartRemoval.thorough"),
      },
    ];

    return (
      <SettingContainer
        settingKeys={["restart_removal"]}
        title={t("settings.advanced.restartRemoval.title")}
        description={t("settings.advanced.restartRemoval.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        tooltipPosition="bottom"
      >
        <Dropdown
          options={options}
          selectedValue={selected}
          onSelect={(value) =>
            updateSetting("restart_removal", value as RestartRemovalValue)
          }
          disabled={isUpdating("restart_removal")}
        />
      </SettingContainer>
    );
  },
);

RestartRemoval.displayName = "RestartRemoval";
