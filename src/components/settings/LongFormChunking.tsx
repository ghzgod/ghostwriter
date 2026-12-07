import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const LongFormChunking: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="long_form_chunking"
    labelKey="settings.advanced.longFormChunking.title"
    descKey="settings.advanced.longFormChunking.description"
    fallback
    {...props}
  />
);
