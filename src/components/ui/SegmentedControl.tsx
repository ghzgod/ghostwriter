import React, { useRef } from "react";

export interface SegmentOption {
  value: string;
  label: string;
}

interface SegmentedControlProps {
  options: SegmentOption[];
  value: string;
  onChange: (value: string) => void;
  ariaLabel: string;
  /** Gives each tab the id `${idPrefix}-tab-${value}` so a panel can name it. */
  idPrefix?: string;
}

/**
 * A row of equal-width tabs drawn as one control, as in macOS. Arrow keys move
 * the selection (mirrored in right-to-left text), Home and End jump to the ends.
 */
export const SegmentedControl: React.FC<SegmentedControlProps> = ({
  options,
  value,
  onChange,
  ariaLabel,
  idPrefix,
}) => {
  const listRef = useRef<HTMLDivElement>(null);

  const select = (index: number) => {
    const next = options[index];
    if (!next) return;
    onChange(next.value);
    listRef.current
      ?.querySelectorAll<HTMLButtonElement>('[role="tab"]')
      [index]?.focus();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    const current = options.findIndex((o) => o.value === value);
    const rtl =
      listRef.current !== null &&
      getComputedStyle(listRef.current).direction === "rtl";
    const last = options.length - 1;
    let target: number;
    switch (e.key) {
      case "ArrowRight":
        target = rtl ? Math.max(current - 1, 0) : Math.min(current + 1, last);
        break;
      case "ArrowLeft":
        target = rtl ? Math.min(current + 1, last) : Math.max(current - 1, 0);
        break;
      case "Home":
        target = 0;
        break;
      case "End":
        target = last;
        break;
      default:
        return;
    }
    e.preventDefault();
    select(target);
  };

  return (
    <div
      ref={listRef}
      role="tablist"
      aria-label={ariaLabel}
      onKeyDown={onKeyDown}
      className="inline-grid auto-cols-fr grid-flow-col rounded-[7px] bg-[color-mix(in_srgb,var(--text)_7%,transparent)] p-0.5"
    >
      {options.map((option) => {
        const selected = option.value === value;
        return (
          <button
            key={option.value}
            type="button"
            role="tab"
            id={idPrefix ? `${idPrefix}-tab-${option.value}` : undefined}
            aria-selected={selected}
            tabIndex={selected ? 0 : -1}
            onClick={() => onChange(option.value)}
            className={`h-6 min-w-24 cursor-pointer rounded-[5px] px-3 text-[13px] transition-colors duration-150 focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent ${
              selected
                ? "bg-[var(--control)] text-text shadow-[var(--control-shadow)]"
                : "text-[color-mix(in_srgb,var(--text2)_75%,var(--text))] hover:text-text"
            }`}
          >
            {/* The bold label's width is reserved by a hidden pseudo-element, so
                picking a tab never nudges the control and the text exists once. */}
            <span
              data-label={option.label}
              className={`block after:invisible after:block after:h-0 after:overflow-hidden after:font-medium after:content-[attr(data-label)] ${selected ? "font-medium" : ""}`}
            >
              {option.label}
            </span>
          </button>
        );
      })}
    </div>
  );
};
