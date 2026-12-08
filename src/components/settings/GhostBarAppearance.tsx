import React, { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { SettingContainer, type SettingRowProps } from "../ui/SettingContainer";
import { Slider } from "../ui/Slider";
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

const SWATCH =
  "relative size-5 flex-none cursor-pointer rounded-full border border-line-strong focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent has-disabled:cursor-not-allowed has-disabled:opacity-50 disabled:cursor-not-allowed disabled:opacity-50";
const SELECTED = "outline-2 outline-solid outline-offset-2 outline-accent";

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
  const isCustom = !PRESETS.some((p) => p.color === color);
  const customLabel = t("settings.advanced.overlay.color.custom");

  // The native picker fires `input` on every drag; save only the final pick.
  const pickerRef = useRef<HTMLInputElement>(null);
  const savedColor = useRef(color);
  savedColor.current = color;
  useEffect(() => {
    const picker = pickerRef.current;
    if (!picker) return;
    const commit = () => {
      const next = picker.value.toLowerCase();
      if (next !== savedColor.current) updateSetting("overlay_color", next);
    };
    picker.addEventListener("change", commit);
    return () => picker.removeEventListener("change", commit);
  }, [updateSetting]);
  useEffect(() => {
    if (pickerRef.current) pickerRef.current.value = color;
  }, [color]);

  return (
    <>
      <SettingContainer
        title={t("settings.advanced.overlay.color.title")}
        description={t("settings.advanced.overlay.color.description")}
        descriptionMode={descriptionMode}
        grouped={grouped}
      >
        <div
          role="group"
          aria-label={t("settings.advanced.overlay.color.title")}
          className="flex items-center gap-2"
        >
          {PRESETS.map(({ id, color: swatch }) => {
            const name = t(`settings.advanced.overlay.color.options.${id}`);
            const selected = color === swatch;
            return (
              <button
                key={id}
                type="button"
                aria-pressed={selected}
                title={name}
                aria-label={name}
                disabled={busy}
                onClick={() => updateSetting("overlay_color", swatch)}
                className={`${SWATCH} ${selected ? SELECTED : ""}`}
                style={{ backgroundColor: swatch }}
              />
            );
          })}
          <label
            title={customLabel}
            className={`${SWATCH} overflow-hidden ${isCustom ? SELECTED : ""}`}
            style={
              isCustom
                ? { backgroundColor: color }
                : {
                    backgroundImage:
                      "conic-gradient(#ff3b30, #ff9500, #ffcc00, #34c759, #5ac8fa, #007aff, #af52de, #ff3b30)",
                  }
            }
          >
            <input
              ref={pickerRef}
              type="color"
              defaultValue={color}
              aria-label={customLabel}
              disabled={busy}
              className="absolute inset-0 size-full cursor-pointer opacity-0 disabled:cursor-not-allowed"
            />
          </label>
        </div>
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
        formatValue={(value) => `${value}%`}
        onReset={() => updateSetting("overlay_opacity", DEFAULT_OPACITY)}
        atDefault={opacity === DEFAULT_OPACITY}
        disabled={isUpdating("overlay_opacity")}
      />
    </>
  );
};
