import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const ShowTrayIcon: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="show_tray_icon"
    labelKey="settings.advanced.showTrayIcon.label"
    descKey="settings.advanced.showTrayIcon.description"
    fallback
    tooltipPosition="bottom"
    {...props}
  />
);
