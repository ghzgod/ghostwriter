import React from "react";
import { useTranslation } from "react-i18next";
import { ChevronRight } from "lucide-react";
import { osType } from "@/lib/utils/os";
import { MicrophoneSelector } from "../MicrophoneSelector";
import { ChannelSelector } from "../ChannelSelector";
import { ShortcutInput } from "../ShortcutInput";
import { SettingsGroup, SettingsPage } from "../../ui/SettingsGroup";
import { OutputDeviceSelector } from "../OutputDeviceSelector";
import { ShortcutActivationSetting } from "../ShortcutActivation";
import { SoundPicker } from "../SoundPicker";
import { useSettings } from "../../../hooks/useSettings";
import { VolumeSlider } from "../VolumeSlider";
import { MuteWhileRecording } from "../MuteWhileRecording";
import { PauseMediaWhileRecording } from "../PauseMediaWhileRecording";
import { ModelSettingsCard, useCurrentModelName } from "./ModelSettingsCard";
import { PreferredLanguages } from "../PreferredLanguages";
import { ChineseScriptSetting } from "../ChineseScript";
import { PowerSavingSetting } from "../PowerSavingSetting";
import { isChinese } from "@/lib/utils/languageSuggestions";
import { AutostartToggle } from "../AutostartToggle";
import { ShowTrayIcon } from "../ShowTrayIcon";
import { CloseWindowAction } from "../CloseWindowAction";
import { ThemeSelector } from "../ThemeSelector";
import { AppIconColor } from "../AppIconColor";
import { AppLanguageSelector } from "../AppLanguageSelector";
import { ShowWhatsNewOnUpdate } from "../ShowWhatsNewOnUpdate";
import { UpdateChecksToggle } from "../UpdateChecksToggle";

interface GeneralSettingsProps {
  /** Opens the Models page (the Model row drills into it). */
  onOpenModels?: () => void;
}

export const GeneralSettings: React.FC<GeneralSettingsProps> = ({
  onOpenModels,
}) => {
  const { t } = useTranslation();
  const { audioFeedbackEnabled, getSetting } = useSettings();
  const modelName = useCurrentModelName();
  const isLinux = osType() === "linux";
  // Only for Chinese speakers, or anyone who already picked a script.
  const speaksChinese =
    (getSetting("spoken_languages") ?? []).some(isChinese) ||
    (getSetting("chinese_script") ?? "as_transcribed") !== "as_transcribed";
  return (
    <SettingsPage title={t("settings.general.title")}>
      <SettingsGroup title={t("settings.general.shortcutsHeading")}>
        <ShortcutInput
          shortcutId="transcribe"
          grouped={true}
          descriptionMode="inline"
        />
        <ShortcutActivationSetting descriptionMode="tooltip" grouped={true} />
        {/* Cancel shortcut remains hidden on Linux because of dynamic shortcut instability. */}
        {!isLinux && <ShortcutInput shortcutId="cancel" grouped={true} />}
      </SettingsGroup>
      <SettingsGroup title={t("settings.general.speech")}>
        <PreferredLanguages descriptionMode="tooltip" grouped={true} />
        {speaksChinese && (
          <ChineseScriptSetting descriptionMode="tooltip" grouped={true} />
        )}
        <ModelSettingsCard />
        <button
          type="button"
          onClick={onOpenModels}
          className="flex min-h-11 w-full cursor-pointer items-center gap-3 px-4 py-2 text-start transition-colors duration-150 first:rounded-t-[10px] last:rounded-b-[10px] hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:-outline-offset-2 focus-visible:outline-accent"
        >
          <span className="min-w-0 flex-1">
            {t("settings.general.speechModel")}
          </span>
          <span className="-me-[6px] flex min-w-0 items-center gap-1 text-text2">
            <span className="min-w-0 truncate">{modelName}</span>
            <ChevronRight
              className="size-4 flex-none rtl:rotate-180"
              aria-hidden="true"
            />
          </span>
        </button>
      </SettingsGroup>
      <SettingsGroup title={t("settings.sound.microphone.title")}>
        <MicrophoneSelector descriptionMode="tooltip" grouped={true} />
        <ChannelSelector descriptionMode="tooltip" grouped={true} />
        <MuteWhileRecording descriptionMode="tooltip" grouped={true} />
        <PauseMediaWhileRecording descriptionMode="tooltip" grouped={true} />
      </SettingsGroup>
      <SettingsGroup title={t("settings.general.powerSaving.heading")}>
        <PowerSavingSetting grouped={true} />
      </SettingsGroup>
      <SettingsGroup title={t("settings.sound.soundsTitle")}>
        <SoundPicker descriptionMode="tooltip" grouped={true} />
        {audioFeedbackEnabled && (
          <>
            <VolumeSlider />
            <OutputDeviceSelector descriptionMode="tooltip" grouped={true} />
          </>
        )}
      </SettingsGroup>
      <SettingsGroup title={t("settings.advanced.groups.app")}>
        <AutostartToggle descriptionMode="tooltip" grouped={true} />
        <ShowTrayIcon descriptionMode="tooltip" grouped={true} />
        <CloseWindowAction descriptionMode="tooltip" grouped={true} />
        <ThemeSelector descriptionMode="tooltip" grouped={true} />
        <AppIconColor descriptionMode="tooltip" grouped={true} />
        <AppLanguageSelector descriptionMode="tooltip" grouped={true} />
        <UpdateChecksToggle descriptionMode="tooltip" grouped={true} />
        <ShowWhatsNewOnUpdate descriptionMode="tooltip" grouped={true} />
      </SettingsGroup>
    </SettingsPage>
  );
};
