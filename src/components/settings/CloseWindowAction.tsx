import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import { useOsType } from "../../hooks/useOsType";
import type { CloseWindowAction as CloseWindowActionValue } from "@/bindings";

export const CloseWindowAction: React.FC<SettingRowProps> = React.memo(
  ({ descriptionMode = "tooltip", grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();
    const osType = useOsType();

    const selected = (getSetting("close_window_action") ??
      "keep_running") as CloseWindowActionValue;

    const options = [
      {
        value: "keep_running",
        label: t(
          osType === "macos"
            ? "settings.advanced.closeWindowAction.options.keepRunningMenuBar"
            : "settings.advanced.closeWindowAction.options.keepRunningTray",
        ),
      },
      {
        value: "quit",
        label: t("settings.advanced.closeWindowAction.options.quit"),
      },
    ];

    return (
      <SettingContainer
        settingKeys={["close_window_action"]}
        title={t("settings.advanced.closeWindowAction.label")}
        description={t("settings.advanced.closeWindowAction.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        tooltipPosition="bottom"
      >
        <Dropdown
          options={options}
          selectedValue={selected}
          onSelect={(value) =>
            updateSetting(
              "close_window_action",
              value as CloseWindowActionValue,
            )
          }
          disabled={isUpdating("close_window_action")}
        />
      </SettingContainer>
    );
  },
);

CloseWindowAction.displayName = "CloseWindowAction";
