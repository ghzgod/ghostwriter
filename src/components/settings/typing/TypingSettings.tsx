import React from "react";
import { useTranslation } from "react-i18next";
import { useOsType } from "@/hooks/useOsType";
import { useSettings } from "@/hooks/useSettings";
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
  const { getSetting } = useSettings();
  const osType = useOsType();

  // Only what can affect the chosen way of entering text is shown. Hidden
  // settings keep their values for when it changes back.
  const method = getSetting("paste_method");
  const enters = method !== "none";
  const pastes = enters && method !== "direct" && method !== "external_script";
  // Reliable Paste waits for the text to be read instead of for a set time.
  const timed = !(
    (osType === "macos" || osType === "windows") &&
    getSetting("reliable_paste")
  );
  const outputsText =
    enters || getSetting("clipboard_handling") === "copy_to_clipboard";
  const keptNowhere = !outputsText && getSetting("history_retention") === "off";

  return (
    <SettingsPage title={t("sidebar.typing")}>
      <SettingsGroup title={t("settings.typing.entryTitle")}>
        <PasteMethodSetting grouped={true} />
        <TypingToolSetting grouped={true} />
        {enters && <AutoSubmit grouped={true} />}
        <ClipboardHandlingSetting grouped={true} />
        {outputsText && <AppendTrailingSpace grouped={true} />}
      </SettingsGroup>
      {keptNowhere && (
        <p role="status" className="-mt-3 ms-4 text-xs text-warn">
          {t("settings.typing.keptNowhere")}
        </p>
      )}
      {pastes && (
        <SettingsGroup title={t("settings.typing.timingTitle")}>
          <ReliablePasteToggle grouped={true} />
          {timed && (
            <>
              <PasteDelay grouped={true} />
              <PasteDelay
                grouped={true}
                settingKey="paste_delay_after_ms"
                labelKey="settings.debug.pasteDelayAfter.title"
                descriptionKey="settings.debug.pasteDelayAfter.description"
              />
            </>
          )}
        </SettingsGroup>
      )}
      <RestoreDefaults />
    </SettingsPage>
  );
};
