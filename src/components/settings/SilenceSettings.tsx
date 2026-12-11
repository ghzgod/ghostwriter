import React from "react";
import { useTranslation } from "react-i18next";
import type { SettingRowProps } from "../ui/SettingContainer";
import { Slider } from "../ui/Slider";
import { SettingToggle } from "./SettingToggle";
import { useSettings } from "../../hooks/useSettings";

const DEFAULT_TIMEOUT_SECS = 60;
const MIN_TIMEOUT_SECS = 10;
const MAX_TIMEOUT_SECS = 300;

/** What to do with a dictation that never hears speech. */
export const SilenceSettings: React.FC<SettingRowProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const enabled = getSetting("silence_timeout_enabled") ?? true;
  const secs = getSetting("silence_timeout_secs") ?? DEFAULT_TIMEOUT_SECS;

  const formatTimeout = (value: number) => {
    const minutes = Math.floor(value / 60);
    const seconds = value % 60;
    if (minutes === 0) {
      return t("settings.advanced.silence.timeout.seconds", { seconds });
    }
    if (seconds === 0) {
      return t("settings.advanced.silence.timeout.minutes", { minutes });
    }
    return t("settings.advanced.silence.timeout.minutesSeconds", {
      minutes,
      seconds,
    });
  };

  return (
    <>
      <SettingToggle
        settingKey="cancel_when_nothing_heard"
        labelKey="settings.advanced.silence.cancelWhenNothingHeard.label"
        descKey="settings.advanced.silence.cancelWhenNothingHeard.description"
        fallback={true}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
      <SettingToggle
        settingKey="silence_timeout_enabled"
        labelKey="settings.advanced.silence.stopWhenSilent.label"
        descKey="settings.advanced.silence.stopWhenSilent.description"
        fallback={true}
        descriptionMode={descriptionMode}
        grouped={grouped}
      />
      {enabled && (
        <Slider
          value={secs}
          onChange={(value: number) =>
            updateSetting("silence_timeout_secs", value)
          }
          min={MIN_TIMEOUT_SECS}
          max={MAX_TIMEOUT_SECS}
          step={5}
          label={t("settings.advanced.silence.timeout.label")}
          description={t("settings.advanced.silence.timeout.description")}
          descriptionMode={descriptionMode}
          grouped={grouped}
          settingKeys={["silence_timeout_secs"]}
          valueWidth={84}
          formatValue={formatTimeout}
          onReset={() =>
            updateSetting("silence_timeout_secs", DEFAULT_TIMEOUT_SECS)
          }
          atDefault={secs === DEFAULT_TIMEOUT_SECS}
          disabled={isUpdating("silence_timeout_secs")}
        />
      )}
    </>
  );
};
