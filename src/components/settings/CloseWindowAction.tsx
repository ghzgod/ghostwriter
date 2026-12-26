import React, { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import { useOsType } from "../../hooks/useOsType";
import {
  commands,
  type CloseWindowAction as CloseWindowActionValue,
  type TrayAvailability,
} from "@/bindings";

export const CloseWindowAction: React.FC<SettingRowProps> = React.memo(
  ({ grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating } = useSettings();
    const osType = useOsType();

    const [tray, setTray] = useState<TrayAvailability>();
    useEffect(() => {
      commands
        .getTrayAvailability()
        .then(setTray)
        .catch((error) => console.warn("Tray availability unknown:", error));
    }, []);

    const hasTray =
      (getSetting("show_tray_icon") ?? true) &&
      !tray?.disabled_at_launch &&
      (tray?.created ?? true);
    // Without a tray, --no-tray makes closing quit everywhere but on macOS,
    // where the Dock brings the window back.
    const closeAlwaysQuits =
      osType !== "macos" && (tray?.disabled_at_launch ?? false);

    const selected = closeAlwaysQuits
      ? "quit"
      : ((getSetting("close_window_action") ??
          "keep_running") as CloseWindowActionValue);

    let keepRunningKey =
      osType === "macos"
        ? "settings.advanced.closeWindowAction.options.keepRunningMenuBar"
        : "settings.advanced.closeWindowAction.options.keepRunningTray";
    if (!hasTray) {
      keepRunningKey =
        osType === "macos"
          ? "settings.advanced.closeWindowAction.options.keepRunningDock"
          : "settings.advanced.closeWindowAction.options.keepRunningMinimized";
    }

    const quit = {
      value: "quit",
      label: t("settings.advanced.closeWindowAction.options.quit"),
    };
    const options = closeAlwaysQuits
      ? [quit]
      : [{ value: "keep_running", label: t(keepRunningKey) }, quit];

    return (
      <SettingContainer
        settingKeys={["close_window_action"]}
        title={t("settings.advanced.closeWindowAction.label")}
        description={t("settings.advanced.closeWindowAction.description")}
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
