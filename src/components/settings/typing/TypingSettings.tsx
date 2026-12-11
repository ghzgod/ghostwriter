import React from "react";
import { useTranslation } from "react-i18next";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { MoreOptions } from "../../ui/MoreOptions";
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
      <SettingsGroup>
        <PasteMethodSetting descriptionMode="inline" grouped={true} />
        <TypingToolSetting descriptionMode="tooltip" grouped={true} />
        <AutoSubmit descriptionMode="inline" grouped={true} />
        <ClipboardHandlingSetting descriptionMode="inline" grouped={true} />
        <AppendTrailingSpace descriptionMode="tooltip" grouped={true} />
      </SettingsGroup>
      <MoreOptions pageId="typing">
        <PasteDelay descriptionMode="inline" grouped={true} />
        <PasteDelay
          descriptionMode="inline"
          grouped={true}
          settingKey="paste_delay_after_ms"
          labelKey="settings.debug.pasteDelayAfter.title"
          descriptionKey="settings.debug.pasteDelayAfter.description"
        />
        <ReliablePasteToggle descriptionMode="inline" grouped={true} />
      </MoreOptions>
      <RestoreDefaults />
    </SettingsPage>
  );
};
