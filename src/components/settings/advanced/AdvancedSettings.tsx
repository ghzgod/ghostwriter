import React from "react";
import { useTranslation } from "react-i18next";
import { ShowOverlay } from "../ShowOverlay";
import { ModelUnloadTimeoutSetting } from "../ModelUnloadTimeout";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { PasteMethodSetting } from "../PasteMethod";
import { TypingToolSetting } from "../TypingTool";
import { AutoSubmit } from "../AutoSubmit";
import { AppendTrailingSpace } from "../AppendTrailingSpace";
import { ClipboardHandlingSetting } from "../ClipboardHandling";
import { KeyboardImplementationSelector } from "../debug/KeyboardImplementationSelector";
import { AccelerationSelector } from "../AccelerationSelector";
import { LazyStreamClose } from "../LazyStreamClose";
import { AirPodsMode } from "../AirPodsMode";
import { FillerWordRemoval } from "../FillerWordRemoval";
import { RestartRemoval } from "../RestartRemoval";
import { VadBackendSelector } from "../VadBackendSelector";
import { LanguageDetection } from "../LanguageDetection";
import { VoiceActivityDetection } from "../VoiceActivityDetection";
import { LongFormChunking } from "../LongFormChunking";
import { SilenceSettings } from "../SilenceSettings";

export const AdvancedSettings: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingsPage title={t("sidebar.advanced")}>
      <SettingsGroup title={t("settings.advanced.groups.typing")}>
        <PasteMethodSetting descriptionMode="inline" grouped={true} />
        <TypingToolSetting descriptionMode="tooltip" grouped={true} />
        <AutoSubmit descriptionMode="inline" grouped={true} />
        <ClipboardHandlingSetting descriptionMode="inline" grouped={true} />
        <AppendTrailingSpace descriptionMode="tooltip" grouped={true} />
        <FillerWordRemoval descriptionMode="inline" grouped={true} />
        <RestartRemoval descriptionMode="inline" grouped={true} />
      </SettingsGroup>

      <SettingsGroup title={t("settings.advanced.groups.recording")}>
        <VoiceActivityDetection descriptionMode="inline" grouped={true} />
        <LongFormChunking descriptionMode="inline" grouped={true} />
        <SilenceSettings descriptionMode="inline" grouped={true} />
        <ModelUnloadTimeoutSetting descriptionMode="inline" grouped={true} />
      </SettingsGroup>

      <SettingsGroup title={t("settings.advanced.groups.whileDictating")}>
        <ShowOverlay descriptionMode="tooltip" grouped={true} />
      </SettingsGroup>

      <SettingsGroup title={t("settings.advanced.groups.beta")}>
        <KeyboardImplementationSelector
          descriptionMode="inline"
          grouped={true}
        />
        <AccelerationSelector descriptionMode="inline" grouped={true} />
        <LazyStreamClose descriptionMode="inline" grouped={true} />
        <AirPodsMode descriptionMode="inline" grouped={true} />
        <VadBackendSelector descriptionMode="inline" grouped={true} />
        <LanguageDetection descriptionMode="inline" grouped={true} />
      </SettingsGroup>
    </SettingsPage>
  );
};
