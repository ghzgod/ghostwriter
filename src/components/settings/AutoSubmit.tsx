import React from "react";
import { useTranslation } from "react-i18next";
import { Dropdown } from "../ui/Dropdown";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { useSettings } from "../../hooks/useSettings";
import { useOsType } from "../../hooks/useOsType";
import type { AutoSubmitKey } from "@/bindings";

type AutoSubmitOptionValue = AutoSubmitKey | "off";

export const AutoSubmit: React.FC<SettingRowProps> = React.memo(
  ({ grouped = false }) => {
    const { t } = useTranslation();
    const osType = useOsType();
    const { getSetting, updateSetting, isUpdating } = useSettings();

    const enabled = getSetting("auto_submit") ?? false;
    const selectedKey = (getSetting("auto_submit_key") ||
      "enter") as AutoSubmitKey;
    const selectedValue: AutoSubmitOptionValue = enabled ? selectedKey : "off";
    // macOS names its keys: Return, with the modifier glyphs. Elsewhere it is
    // Enter, with Ctrl and Super spelled out.
    const isMac = osType === "macos";
    const option = (mac: string, other: string) =>
      t(`settings.advanced.autoSubmit.options.${isMac ? mac : other}`);
    const submitWithMetaLabel = option("cmdEnter", "superEnter");

    const autoSubmitOptions = [
      {
        value: "off",
        label: t("settings.advanced.autoSubmit.options.off"),
      },
      {
        value: "enter",
        label: option("enter", "enterOther"),
      },
      {
        value: "ctrl_enter",
        label: option("ctrlEnter", "ctrlEnterOther"),
      },
      {
        value: "cmd_enter",
        label: submitWithMetaLabel,
      },
    ];

    const handleAutoSubmitSelect = async (value: string) => {
      const selected = value as AutoSubmitOptionValue;

      if (selected === "off") {
        await updateSetting("auto_submit", false);
        return;
      }

      const saved = await updateSetting(
        "auto_submit_key",
        selected as AutoSubmitKey,
      );
      // Send stays off rather than pressing a key that wasn't chosen.
      if (saved && !enabled) {
        await updateSetting("auto_submit", true);
      }
    };

    return (
      <SettingContainer
        settingKeys={["auto_submit", "auto_submit_key"]}
        title={t("settings.advanced.autoSubmit.title")}
        description={t("settings.advanced.autoSubmit.description")}
        grouped={grouped}
      >
        <Dropdown
          options={autoSubmitOptions}
          selectedValue={selectedValue}
          onSelect={handleAutoSubmitSelect}
          disabled={isUpdating("auto_submit") || isUpdating("auto_submit_key")}
        />
      </SettingContainer>
    );
  },
);
