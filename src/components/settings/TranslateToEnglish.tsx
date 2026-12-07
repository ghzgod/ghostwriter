import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const TranslateToEnglish: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="translate_to_english"
    labelKey="settings.advanced.translateToEnglish.label"
    descKey="settings.advanced.translateToEnglish.description"
    {...props}
  />
);
