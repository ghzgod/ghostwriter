import React from "react";
import { useTranslation } from "react-i18next";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { MoreOptions } from "../../ui/MoreOptions";
import { RestoreDefaults } from "../../ui/RestoreDefaults";
import { MicrophoneSelector } from "../MicrophoneSelector";
import { ChannelSelector } from "../ChannelSelector";
import { ClamshellMicrophoneSelector } from "../ClamshellMicrophoneSelector";
import { AlwaysOnMicrophone } from "../AlwaysOnMicrophone";
import { MuteWhileRecording } from "../MuteWhileRecording";
import { PauseMediaWhileRecording } from "../PauseMediaWhileRecording";
import { VoiceActivityDetection } from "../VoiceActivityDetection";
import { SilenceSettings } from "../SilenceSettings";
import { LongFormChunking } from "../LongFormChunking";
import { RecordingBuffer } from "../debug/RecordingBuffer";

/** Everything about how Ghostwriter listens: the microphone and when to stop. */
export const RecordingSettings: React.FC = () => {
  const { t } = useTranslation();

  return (
    <SettingsPage title={t("sidebar.recording")}>
      <SettingsGroup title={t("settings.sound.microphone.title")}>
        <MicrophoneSelector descriptionMode="tooltip" grouped={true} />
        <ChannelSelector descriptionMode="tooltip" grouped={true} />
        <ClamshellMicrophoneSelector descriptionMode="tooltip" grouped={true} />
        <AlwaysOnMicrophone descriptionMode="inline" grouped={true} />
        <MuteWhileRecording descriptionMode="tooltip" grouped={true} />
        <PauseMediaWhileRecording descriptionMode="tooltip" grouped={true} />
      </SettingsGroup>
      <SettingsGroup title={t("settings.recording.listening")}>
        <VoiceActivityDetection descriptionMode="inline" grouped={true} />
        <SilenceSettings descriptionMode="inline" grouped={true} />
        <LongFormChunking descriptionMode="inline" grouped={true} />
      </SettingsGroup>
      <MoreOptions pageId="recording">
        <RecordingBuffer descriptionMode="inline" grouped={true} />
      </MoreOptions>
      <RestoreDefaults />
    </SettingsPage>
  );
};
