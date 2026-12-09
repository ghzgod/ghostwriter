import React, { useEffect, useRef } from "react";

export interface Swatch {
  id: string;
  /** Lowercase `#rrggbb`. */
  color: string;
  /** Accessible name and tooltip. */
  label: string;
}

interface ColorSwatchPickerProps {
  /** The saved color, lowercase `#rrggbb`. */
  value: string;
  swatches: readonly Swatch[];
  /** Name of the whole row, for assistive tech. */
  groupLabel: string;
  /** Name of the custom color swatch. */
  customLabel: string;
  /** True while a save is in flight. */
  disabled?: boolean;
  onChange: (color: string) => void;
}

const SWATCH =
  "relative size-5 flex-none cursor-pointer rounded-full border border-line-strong focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent has-disabled:cursor-not-allowed has-disabled:opacity-50 disabled:cursor-not-allowed disabled:opacity-50";
const SELECTED = "outline-2 outline-solid outline-offset-2 outline-accent";

/** A row of preset color swatches plus a custom color picker. */
export const ColorSwatchPicker: React.FC<ColorSwatchPickerProps> = ({
  value,
  swatches,
  groupLabel,
  customLabel,
  disabled = false,
  onChange,
}) => {
  const isCustom = !swatches.some((s) => s.color === value);

  // The native picker fires `input` on every drag; save only the final pick.
  const pickerRef = useRef<HTMLInputElement>(null);
  const savedColor = useRef(value);
  savedColor.current = value;
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  useEffect(() => {
    const picker = pickerRef.current;
    if (!picker) return;
    const commit = () => {
      const next = picker.value.toLowerCase();
      if (next !== savedColor.current) onChangeRef.current(next);
    };
    picker.addEventListener("change", commit);
    return () => picker.removeEventListener("change", commit);
  }, []);
  useEffect(() => {
    if (pickerRef.current) pickerRef.current.value = value;
  }, [value]);

  return (
    <div
      role="group"
      aria-label={groupLabel}
      className="flex items-center gap-2"
    >
      {swatches.map(({ id, color: swatch, label }) => {
        const selected = value === swatch;
        return (
          <button
            key={id}
            type="button"
            aria-pressed={selected}
            title={label}
            aria-label={label}
            disabled={disabled}
            onClick={() => onChange(swatch)}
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
            ? { backgroundColor: value }
            : {
                backgroundImage:
                  "conic-gradient(#ff3b30, #ff9500, #ffcc00, #34c759, #5ac8fa, #007aff, #af52de, #ff3b30)",
              }
        }
      >
        <input
          ref={pickerRef}
          type="color"
          defaultValue={value}
          aria-label={customLabel}
          disabled={disabled}
          className="absolute inset-0 size-full cursor-pointer opacity-0 disabled:cursor-not-allowed"
        />
      </label>
    </div>
  );
};
