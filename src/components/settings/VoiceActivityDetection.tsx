import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const VoiceActivityDetection: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="vad_enabled"
    labelKey="settings.advanced.voiceActivityDetection.title"
    descKey="settings.advanced.voiceActivityDetection.description"
    fallback
    {...props}
  />
);
