import React, { useEffect } from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { deviceName, usePageDataStore } from "@/stores/pageDataStore";
import { useSettings } from "../../hooks/useSettings";

export const ChannelSelector: React.FC<SettingRowProps> = React.memo(
  ({ grouped = false }) => {
    const { t } = useTranslation();
    const { getSetting, updateSetting, isUpdating, isLoading } = useSettings();
    const selectedMicrophone = getSetting("selected_microphone") || "default";
    const selectedChannel = getSetting("selected_channel");
    // Known from startup for the selected microphone, so the row doesn't
    // appear a moment after the page; asked again in case it changed.
    const channelCount = usePageDataStore(
      (s) => s.channels[deviceName(selectedMicrophone)] ?? 1,
    );
    const loadChannels = usePageDataStore((s) => s.loadChannels);
    useEffect(() => {
      void loadChannels(selectedMicrophone);
    }, [selectedMicrophone, loadChannels]);

    // Don't render if the device only has one channel.
    if (channelCount <= 1) {
      return null;
    }

    const handleChannelSelect = async (value: string) => {
      const channel = value === "average" ? null : parseInt(value, 10);
      await updateSetting("selected_channel", channel);
    };

    const options = [
      { value: "average", label: t("settings.sound.channel.average") },
      ...Array.from({ length: channelCount }, (_, index) => ({
        value: index.toString(),
        label: t("settings.sound.channel.channel", { n: index + 1 }),
      })),
    ];

    // An old selection may not exist on a newly selected device. The recorder
    // also falls back to averaging in that case, so reflect that effective value.
    const currentValue =
      selectedChannel == null || selectedChannel >= channelCount
        ? "average"
        : selectedChannel.toString();

    return (
      <SettingContainer
        settingKeys={["selected_channel"]}
        title={t("settings.sound.channel.title")}
        description={t("settings.sound.channel.description")}
        grouped={grouped}
      >
        <Dropdown
          options={options}
          selectedValue={currentValue}
          onSelect={handleChannelSelect}
          disabled={isUpdating("selected_channel") || isLoading}
        />
      </SettingContainer>
    );
  },
);

ChannelSelector.displayName = "ChannelSelector";
