import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const AlwaysOnMicrophone: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="always_on_microphone"
    labelKey="settings.recording.instantStart.label"
    descKey="settings.recording.instantStart.description"
    {...props}
  />
);
