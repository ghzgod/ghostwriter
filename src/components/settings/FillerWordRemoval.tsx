import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const FillerWordRemoval: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="filler_word_removal_enabled"
    labelKey="settings.advanced.fillerWordRemoval.title"
    descKey="settings.advanced.fillerWordRemoval.description"
    fallback
    {...props}
  />
);
