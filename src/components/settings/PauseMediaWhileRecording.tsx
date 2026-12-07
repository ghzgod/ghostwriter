import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const PauseMediaWhileRecording: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="pause_media_while_recording"
    labelKey="settings.debug.pauseMediaWhileRecording.label"
    descKey="settings.debug.pauseMediaWhileRecording.description"
    {...props}
  />
);
