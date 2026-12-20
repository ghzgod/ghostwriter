import React from "react";
import { useTranslation } from "react-i18next";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { RestoreDefaults } from "../../ui/RestoreDefaults";
import { PasteMethodSetting } from "../PasteMethod";
import { TypingToolSetting } from "../TypingTool";
import { AutoSubmit } from "../AutoSubmit";
import { ClipboardHandlingSetting } from "../ClipboardHandling";
import { AppendTrailingSpace } from "../AppendTrailingSpace";
import { PasteDelay } from "../debug/PasteDelay";
import { ReliablePasteToggle } from "../debug/ReliablePaste";

/** How the finished text reaches the app you are writing in. */
export const TypingSettings: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingsPage title={t("sidebar.typing")}>
      <SettingsGroup title={t("settings.typing.entryTitle")}>
        <PasteMethodSetting grouped={true} />
        <TypingToolSetting grouped={true} />
        <AutoSubmit grouped={true} />
        <ClipboardHandlingSetting grouped={true} />
        <AppendTrailingSpace grouped={true} />
      </SettingsGroup>
      <SettingsGroup title={t("settings.typing.timingTitle")}>
        <PasteDelay grouped={true} />
        <PasteDelay
          grouped={true}
          settingKey="paste_delay_after_ms"
          labelKey="settings.debug.pasteDelayAfter.title"
          descriptionKey="settings.debug.pasteDelayAfter.description"
        />
        <ReliablePasteToggle grouped={true} />
      </SettingsGroup>
      <RestoreDefaults />
    </SettingsPage>
  );
};
