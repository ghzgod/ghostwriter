import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const AppendTrailingSpace: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="append_trailing_space"
    labelKey="settings.debug.appendTrailingSpace.label"
    descKey="settings.debug.appendTrailingSpace.description"
    {...props}
  />
);
