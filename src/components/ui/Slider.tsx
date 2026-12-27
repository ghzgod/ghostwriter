import React from "react";
import { useTranslation } from "react-i18next";
import { SettingContainer } from "./SettingContainer";
import { ResetButton } from "./ResetButton";
import type { SettingPath } from "./settingsReset";

interface SliderProps {
  value: number;
  onChange: (value: number) => void;
  min: number;
  max: number;
  step?: number;
  disabled?: boolean;
  label: string;
  description: string;
  grouped?: boolean;
  showValue?: boolean;
  /** Width in px of the reading, for values longer than a few characters. */
  valueWidth?: number;
  formatValue?: (value: number) => string;
  onReset?: () => void;
  isResetting?: boolean;
  /** At its default value: the reset arrow hides, its slot stays. */
  atDefault?: boolean;
  /** Glyphs at the low and high ends of the track, in place of a reading. */
  icons?: [React.ReactNode, React.ReactNode];
  /** The settings this slider controls, for its page's Restore Defaults. */
  settingKeys?: readonly SettingPath[];
}

export const Slider: React.FC<SliderProps> = ({
  value,
  onChange,
  min,
  max,
  step = 0.01,
  disabled = false,
  label,
  description,
  grouped = false,
  showValue = true,
  valueWidth = 44,
  formatValue = (v) => v.toFixed(2),
  onReset,
  isResetting = false,
  atDefault = false,
  icons,
  settingKeys,
}) => {
  const { t, i18n } = useTranslation();
  const fraction = Math.min(1, Math.max(0, (value - min) / (max - min)));
  const handleChange = (e: React.ChangeEvent<HTMLInputElement>) => {
    onChange(parseFloat(e.target.value));
  };

  return (
    <SettingContainer
      title={label}
      description={description}
      grouped={grouped}
      layout="horizontal"
      disabled={disabled}
      settingKeys={settingKeys}
      resetButton={!onReset}
    >
      {/* One line: track, then the reading at a fixed width so the track never
          shifts, all centred on the row's label. */}
      <div
        className="flex items-center gap-2"
        style={{
          width:
            120 +
            (onReset ? 32 : 0) +
            (showValue ? valueWidth + 8 : 0) +
            (!showValue && !onReset ? 44 : 0),
        }}
      >
        {onReset && (
          <ResetButton
            onClick={onReset}
            disabled={disabled || isResetting}
            ariaLabel={t("common.resetSetting", { setting: label })}
            className={`flex-none ${atDefault ? "invisible" : ""}`}
          />
        )}
        <div className="flex h-5 min-w-0 flex-1 items-center gap-2">
          {icons?.[0]}
          <input
            type="range"
            aria-label={label}
            aria-valuetext={formatValue(value)}
            min={min}
            max={max}
            step={step}
            value={value}
            onChange={handleChange}
            disabled={disabled}
            className="h-1 min-w-0 flex-1 cursor-pointer appearance-none rounded-sm focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-4 focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-50"
            style={{
              // The fill ends under the thumb's centre, which travels 7px in from each end.
              // In right-to-left languages the thumb starts at the right.
              background: `linear-gradient(to ${i18n.dir() === "rtl" ? "left" : "right"}, var(--color-background-ui) calc(7px + (100% - 14px) * ${fraction}), var(--color-line-strong) 0)`,
            }}
          />
          {icons?.[1]}
        </div>
        {showValue && (
          <span
            data-testid="slider-value"
            className="flex-none whitespace-nowrap text-end text-xs tabular-nums text-text2"
            style={{ width: valueWidth }}
          >
            <bdi>{formatValue(value)}</bdi>
          </span>
        )}
      </div>
    </SettingContainer>
  );
};
