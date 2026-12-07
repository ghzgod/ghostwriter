import React from "react";
import type { SettingRowProps } from "../ui/SettingContainer";
import { SettingToggle } from "./SettingToggle";

export const LazyStreamClose: React.FC<SettingRowProps> = (props) => (
  <SettingToggle
    settingKey="lazy_stream_close"
    labelKey="settings.advanced.lazyStreamClose.label"
    descKey="settings.advanced.lazyStreamClose.description"
    {...props}
  />
);
