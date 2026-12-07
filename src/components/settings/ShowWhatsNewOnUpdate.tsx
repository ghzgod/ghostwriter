import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const ShowWhatsNewOnUpdate: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="show_whats_new_on_update"
    labelKey="settings.about.whatsNewUpdates.label"
    descKey="settings.about.whatsNewUpdates.description"
    fallback
    {...props}
  />
);
