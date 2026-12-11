import React from "react";
import { useTranslation } from "react-i18next";
import { Volume, Volume2 } from "lucide-react";
import { Slider } from "../ui/Slider";
import { useSettings } from "../../hooks/useSettings";

export const VolumeSlider: React.FC<{ disabled?: boolean }> = ({
  disabled = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting } = useSettings();
  const audioFeedbackVolume = getSetting("audio_feedback_volume") ?? 0.5;

  return (
    <Slider
      settingKeys={["audio_feedback_volume"]}
      value={audioFeedbackVolume}
      onChange={(value: number) =>
        updateSetting("audio_feedback_volume", value)
      }
      min={0}
      max={1}
      label={t("settings.sound.volume.title")}
      description={t("settings.sound.volume.description")}
      descriptionMode="tooltip"
      grouped
      showValue={false}
      formatValue={(value) => `${Math.round(value * 100)}%`}
      icons={[
        <Volume key="low" className="size-4 text-text2" aria-hidden="true" />,
        <Volume2 key="high" className="size-4 text-text2" aria-hidden="true" />,
      ]}
      disabled={disabled}
    />
  );
};
