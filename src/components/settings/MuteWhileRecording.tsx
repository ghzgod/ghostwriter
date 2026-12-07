import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const MuteWhileRecording: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="mute_while_recording"
    labelKey="settings.debug.muteWhileRecording.label"
    descKey="settings.debug.muteWhileRecording.description"
    {...props}
  />
);
