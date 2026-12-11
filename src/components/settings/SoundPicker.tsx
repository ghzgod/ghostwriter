import React, { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Play } from "lucide-react";
import { IconButton } from "../ui/IconButton";
import { Dropdown, DropdownOption } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { useSettingsStore } from "../../stores/settingsStore";
import { useSettings } from "../../hooks/useSettings";
import type { SoundTheme } from "@/bindings";

const OFF = "off";

/** Start and stop sounds: a sound pack, or Off, and Play to hear it. */
export const SoundPicker: React.FC<SettingRowProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const playTestSound = useSettingsStore((state) => state.playTestSound);
  const customSounds = useSettingsStore((state) => state.customSounds);
  const checkCustomSounds = useSettingsStore(
    (state) => state.checkCustomSounds,
  );

  const on = getSetting("audio_feedback") ?? true;
  const theme = getSetting("sound_theme") ?? "marimba";

  useEffect(() => {
    checkCustomSounds();
  }, [checkCustomSounds]);

  const options: DropdownOption[] = [
    { value: "marimba", label: t("settings.sound.packs.marimba") },
    { value: "pop", label: t("settings.sound.packs.pop") },
    { value: "chime", label: t("settings.sound.packs.chime") },
    { value: "ghost", label: t("settings.sound.packs.ghost") },
    { value: "wood", label: t("settings.sound.packs.wood") },
    { value: "glass", label: t("settings.sound.packs.glass") },
    { value: "tick", label: t("settings.sound.packs.tick") },
  ];
  // Custom only when both files exist.
  if (customSounds.start && customSounds.stop) {
    options.push({ value: "custom", label: t("settings.sound.packs.custom") });
  }
  options.push({ value: OFF, label: t("settings.sound.packs.off") });

  const pick = async (value: string) => {
    if (value === OFF) {
      await updateSetting("audio_feedback", false);
      return;
    }
    if (value !== theme)
      await updateSetting("sound_theme", value as SoundTheme);
    if (!on) await updateSetting("audio_feedback", true);
  };

  const play = async () => {
    await playTestSound("start");
    await playTestSound("stop");
  };

  return (
    <SettingContainer
      settingKeys={["sound_theme", "audio_feedback"]}
      title={t("settings.sound.audioFeedback.label")}
      description={t("settings.sound.audioFeedback.description")}
      descriptionMode={descriptionMode}
      grouped={grouped}
      layout="horizontal"
      control="free"
    >
      <div className="flex items-center gap-2">
        <IconButton
          title={t("settings.sound.play")}
          onClick={() => void play()}
          disabled={!on}
        >
          <Play size={16} />
        </IconButton>
        <Dropdown
          selectedValue={on ? theme : OFF}
          onSelect={pick}
          options={options}
          onOpen={checkCustomSounds}
          disabled={isUpdating("audio_feedback") || isUpdating("sound_theme")}
        />
      </div>
    </SettingContainer>
  );
};
