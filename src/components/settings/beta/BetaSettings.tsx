import React from "react";
import { useTranslation } from "react-i18next";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { RestoreDefaults } from "../../ui/RestoreDefaults";
import { KeyboardImplementationSelector } from "../debug/KeyboardImplementationSelector";
import { AccelerationSelector } from "../AccelerationSelector";
import { LazyStreamClose } from "../LazyStreamClose";
import { AirPodsMode } from "../AirPodsMode";
import { VadBackendSelector } from "../VadBackendSelector";
import { LanguageDetection } from "../LanguageDetection";

/** Experiments: they may change or go away. */
export const BetaSettings: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingsPage title={t("sidebar.beta")}>
      <p className="-mt-2 ms-4 text-xs text-text2">
        {t("settings.beta.intro")}
      </p>
      <SettingsGroup>
        <KeyboardImplementationSelector grouped={true} />
        <AccelerationSelector grouped={true} />
        <LazyStreamClose grouped={true} />
        <AirPodsMode grouped={true} />
        <VadBackendSelector grouped={true} />
        <LanguageDetection grouped={true} />
      </SettingsGroup>
      <RestoreDefaults />
    </SettingsPage>
  );
};
