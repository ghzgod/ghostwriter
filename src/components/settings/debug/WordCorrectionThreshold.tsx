import React from "react";
import type { SettingRowProps } from "@/components/ui/SettingContainer";
import { useTranslation } from "react-i18next";
import { Slider } from "../../ui/Slider";
import { useSettings } from "../../../hooks/useSettings";

export const WordCorrectionThreshold: React.FC<SettingRowProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { settings, updateSetting, resetSetting, isUpdating, isDefault } =
    useSettings();

  const handleThresholdChange = (value: number) => {
    updateSetting("word_correction_threshold", value);
  };

  return (
    <Slider
      settingKeys={["word_correction_threshold"]}
      value={settings?.word_correction_threshold ?? 0.18}
      onChange={handleThresholdChange}
      onReset={() => resetSetting("word_correction_threshold")}
      isResetting={isUpdating("word_correction_threshold")}
      atDefault={isDefault("word_correction_threshold")}
      min={0.0}
      max={1.0}
      label={t("settings.debug.wordCorrectionThreshold.title")}
      description={t("settings.debug.wordCorrectionThreshold.description")}
      descriptionMode={descriptionMode}
      grouped={grouped}
    />
  );
};
