import React from "react";
import { useTranslation } from "react-i18next";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { Slider } from "../ui/Slider";
import { ColorSwatchPicker } from "../ui/ColorSwatchPicker";
import { useSettings } from "../../hooks/useSettings";

const DEFAULT_OPACITY = 94;
const DEFAULT_COLOR = "#1c1c1e";

const PRESETS = [
  { id: "graphite", color: "#1c1c1e" },
  { id: "black", color: "#000000" },
  { id: "midnight", color: "#18223a" },
  { id: "forest", color: "#1b3326" },
  { id: "plum", color: "#2e1f36" },
  { id: "paper", color: "#f2f2f7" },
] as const;

/** The Ghost Bar's background color and opacity. */
export const GhostBarAppearance: React.FC<SettingRowProps> = ({
  descriptionMode = "tooltip",
  grouped = false,
}) => {
  const { t } = useTranslation();
  const { getSetting, updateSetting, isUpdating } = useSettings();
  const stored = getSetting("overlay_color");
  const color = (
    typeof stored === "string" && /^#[0-9a-f]{6}$/i.test(stored)
      ? stored
      : DEFAULT_COLOR
  ).toLowerCase();
  const opacity = getSetting("overlay_opacity") ?? DEFAULT_OPACITY;
  const busy = isUpdating("overlay_color");
  const swatches = PRESETS.map(({ id, color: swatch }) => ({
    id,
    color: swatch,
    label: t(`settings.advanced.overlay.color.options.${id}`),
  }));

  return (
    <>
      <SettingContainer
        settingKeys={["overlay_color"]}
        title={t("settings.advanced.overlay.color.title")}
        description={t("settings.advanced.overlay.color.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <ColorSwatchPicker
          value={color}
          swatches={swatches}
          groupLabel={t("settings.advanced.overlay.color.title")}
          customLabel={t("settings.advanced.overlay.color.custom")}
          disabled={busy}
          onChange={(next) => updateSetting("overlay_color", next)}
        />
      </SettingContainer>

      <Slider
        value={opacity}
        onChange={(value: number) => updateSetting("overlay_opacity", value)}
        min={40}
        max={100}
        step={1}
        label={t("settings.advanced.overlay.opacity.title")}
        description={t("settings.advanced.overlay.opacity.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
        settingKeys={["overlay_opacity"]}
        formatValue={(value) => `${value}%`}
        onReset={() => updateSetting("overlay_opacity", DEFAULT_OPACITY)}
        atDefault={opacity === DEFAULT_OPACITY}
        disabled={isUpdating("overlay_opacity")}
      />
    </>
  );
};
