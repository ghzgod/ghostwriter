import React from "react";
import { useTranslation } from "react-i18next";
import { platform } from "@tauri-apps/plugin-os";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { ColorSwatchPicker } from "../ui/ColorSwatchPicker";
import { DEFAULT_APP_ICON_COLOR } from "../icons/appIcon";
import { useSettings } from "../../hooks/useSettings";

const PRESETS = [
  { id: "graphite", color: DEFAULT_APP_ICON_COLOR },
  { id: "blue", color: "#0a84ff" },
  { id: "black", color: "#000000" },
  { id: "midnight", color: "#18223a" },
  { id: "forest", color: "#1b3326" },
  { id: "plum", color: "#2e1f36" },
  { id: "paper", color: "#f2f2f7" },
] as const;

/** The color of Ghostwriter's icon in the app, and in the Dock on macOS. */
export const AppIconColor: React.FC<SettingRowProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const stored = getSetting("app_icon_color");
  const color = (
    typeof stored === "string" && /^#[0-9a-f]{6}$/i.test(stored)
      ? stored
      : DEFAULT_APP_ICON_COLOR
  ).toLowerCase();
  const swatches = PRESETS.map(({ id, color: swatch }) => ({
    id,
    color: swatch,
    label: t(`settings.general.appIcon.options.${id}`),
  }));
  const description =
    platform() === "macos"
      ? t("settings.general.appIcon.descriptions.mac")
      : t("settings.general.appIcon.descriptions.other");

  return (
    <SettingContainer
      settingKeys={["app_icon_color"]}
      title={t("settings.general.appIcon.title")}
      description={description}
      descriptionMode={descriptionMode}
      grouped={grouped}
    >
      <ColorSwatchPicker
        value={color}
        swatches={swatches}
        groupLabel={t("settings.general.appIcon.title")}
        customLabel={t("settings.general.appIcon.custom")}
        disabled={isUpdating("app_icon_color")}
        onChange={(next) => updateSetting("app_icon_color", next)}
      />
    </SettingContainer>
  );
};
