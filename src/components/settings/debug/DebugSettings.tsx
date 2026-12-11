import React from "react";
import { useTranslation } from "react-i18next";
import { LogLevelSelector } from "./LogLevelSelector";
import { LiveLogViewer } from "./LiveLogViewer";
import { LanguageDetectionWindow } from "./LanguageDetectionWindow";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { WhatsNewPreview } from "./WhatsNewPreview";
import { KeyboardDiagnostic } from "./KeyboardDiagnostic";
import { useOsType } from "../../../hooks/useOsType";
import { DebugRun, OnboardingPreview } from "./OnboardingPreview";
import type { OnboardingStep } from "../../onboarding/onboardingStore";

interface DebugSettingsProps {
  onPreviewOnboarding: (step: OnboardingStep) => void;
  onRunOnboarding: () => void;
  onRunModelMigration: () => void;
}

export const DebugSettings: React.FC<DebugSettingsProps> = ({
  onPreviewOnboarding,
  onRunOnboarding,
  onRunModelMigration,
}) => {
  const { t } = useTranslation();
  const osType = useOsType();

  return (
    <SettingsPage title={t("settings.debug.title")}>
      <SettingsGroup title={t("settings.debug.groups.onboarding")}>
        <WhatsNewPreview descriptionMode="tooltip" grouped={true} />
        <OnboardingPreview
          onPreview={onPreviewOnboarding}
          descriptionMode="tooltip"
          grouped={true}
        />
        <DebugRun
          run="onboardingRun"
          onRun={onRunOnboarding}
          descriptionMode="tooltip"
          grouped={true}
        />
        <DebugRun
          run="modelMigration"
          onRun={onRunModelMigration}
          descriptionMode="inline"
          grouped={true}
        />
      </SettingsGroup>
      <SettingsGroup title={t("settings.debug.groups.recording")}>
        <LanguageDetectionWindow descriptionMode="inline" grouped={true} />
      </SettingsGroup>
      {osType === "macos" && (
        <SettingsGroup title={t("settings.debug.groups.keyboard")}>
          <KeyboardDiagnostic />
        </SettingsGroup>
      )}
      <SettingsGroup title={t("settings.debug.groups.logs")}>
        <LogLevelSelector grouped={true} />
        <LiveLogViewer descriptionMode="tooltip" grouped={true} />
      </SettingsGroup>
    </SettingsPage>
  );
};
