import React from "react";
import { Dropdown } from "../ui/Dropdown";
import { useSettings } from "../../hooks/useSettings";

export type DeviceSettingKey =
  | "selected_microphone"
  | "clamshell_microphone"
  | "selected_output_device";

interface DeviceDropdownProps {
  settingKey: DeviceSettingKey;
  kind: "input" | "output";
  loadingLabel: string;
  placeholder: string;
  disabled?: boolean;
  tone?: "brand" | "neutral";
  /** After a device is picked and saved. */
  onPicked?: () => void;
}

/** A dropdown over the audio devices, saved under one device setting. */
export const DeviceDropdown: React.FC<DeviceDropdownProps> = ({
  settingKey,
  kind,
  loadingLabel,
  placeholder,
  disabled = false,
  tone,
  onPicked,
}) => {
  const {
    getSetting,
    updateSetting,
    isUpdating,
    isLoading,
    audioDevices,
    outputDevices,
    refreshAudioDevices,
    refreshOutputDevices,
  } = useSettings();

  const devices = kind === "input" ? audioDevices : outputDevices;
  const refresh = kind === "input" ? refreshAudioDevices : refreshOutputDevices;

  const stored = getSetting(settingKey);
  const selected = stored === "default" ? "Default" : stored || "Default";

  const options = devices.map((device) => ({
    value: device.name,
    label: device.name,
  }));

  const select = async (deviceName: string) => {
    await updateSetting(settingKey, deviceName);
    onPicked?.();
  };

  const waiting = isLoading || devices.length === 0;

  return (
    <Dropdown
      options={options}
      selectedValue={selected}
      onSelect={select}
      placeholder={waiting ? loadingLabel : placeholder}
      disabled={disabled || isUpdating(settingKey) || waiting}
      onOpen={refresh}
      tone={tone}
    />
  );
};
