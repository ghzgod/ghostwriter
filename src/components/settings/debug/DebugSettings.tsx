import React from "react";
import { useTranslation } from "react-i18next";
import { WordCorrectionThreshold } from "./WordCorrectionThreshold";
import { LogLevelSelector } from "./LogLevelSelector";
import { LiveLogViewer } from "./LiveLogViewer";
import { PasteDelay } from "./PasteDelay";
import { HoldThreshold } from "./HoldThreshold";
import { ReliablePasteToggle } from "./ReliablePaste";
import { RecordingBuffer } from "./RecordingBuffer";
import { LanguageDetectionWindow } from "./LanguageDetectionWindow";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { AlwaysOnMicrophone } from "../AlwaysOnMicrophone";
import { ClamshellMicrophoneSelector } from "../ClamshellMicrophoneSelector";
import { UPDATES_AVAILABLE } from "@/lib/updates";
import { UpdateChecksToggle } from "../UpdateChecksToggle";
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
        {UPDATES_AVAILABLE && (
          <UpdateChecksToggle descriptionMode="tooltip" grouped={true} />
        )}
      </SettingsGroup>
      <SettingsGroup title={t("settings.debug.groups.timing")}>
        <WordCorrectionThreshold descriptionMode="inline" grouped={true} />
        <PasteDelay descriptionMode="inline" grouped={true} />
        <PasteDelay
          descriptionMode="inline"
          grouped={true}
          settingKey="paste_delay_after_ms"
          labelKey="settings.debug.pasteDelayAfter.title"
          descriptionKey="settings.debug.pasteDelayAfter.description"
        />
        <ReliablePasteToggle descriptionMode="inline" grouped={true} />
        <HoldThreshold descriptionMode="inline" grouped={true} />
      </SettingsGroup>
      <SettingsGroup title={t("settings.debug.groups.recording")}>
        <AlwaysOnMicrophone descriptionMode="inline" grouped={true} />
        <ClamshellMicrophoneSelector descriptionMode="tooltip" grouped={true} />
        <RecordingBuffer descriptionMode="inline" grouped={true} />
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
