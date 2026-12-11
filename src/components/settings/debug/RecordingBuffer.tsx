import React from "react";
import type { SettingRowProps } from "@/components/ui/SettingContainer";
import { useTranslation } from "react-i18next";
import { Slider } from "../../ui/Slider";
import { useSettings } from "../../../hooks/useSettings";

export const RecordingBuffer: React.FC<SettingRowProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { settings, updateSetting, resetSetting, isUpdating, isDefault } =
    useSettings();

  const handleBufferChange = (value: number) => {
    updateSetting("extra_recording_buffer_ms", value);
  };

  return (
    <Slider
      settingKeys={["extra_recording_buffer_ms"]}
      value={settings?.extra_recording_buffer_ms ?? 0}
      onChange={handleBufferChange}
      onReset={() => resetSetting("extra_recording_buffer_ms")}
      isResetting={isUpdating("extra_recording_buffer_ms")}
      atDefault={isDefault("extra_recording_buffer_ms")}
      min={0}
      max={1500}
      step={50}
      label={t("settings.debug.recordingBuffer.title")}
      description={t("settings.debug.recordingBuffer.description")}
      descriptionMode={descriptionMode}
      grouped={grouped}
      formatValue={(v) => `${v} ms`}
    />
  );
};
