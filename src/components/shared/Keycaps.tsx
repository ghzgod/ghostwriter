import React from "react";
import {
  bindingKeys,
  isOnlyModifiers,
  keycapLabel,
  keycapLabels,
  splitDoubleTap,
  TWICE_MARK,
  type OSType,
} from "@/lib/utils/keyboard";

interface KeycapsProps {
  /** The binding to draw, e.g. "option+space". */
  binding: string;
  osType: OSType;
  /** sm: standalone; screen: Demo's drawn screen; line: inline in body text; field: inside a 24px field. */
  size?: "sm" | "screen" | "line" | "field";
  /** Draw every key as held down. */
  pressed?: boolean;
  /** A combination still being captured: dashed. */
  partial?: boolean;
  /** Brighten the keys on hover/focus of a parent `group/keycaps` control. */
  lift?: boolean;
  className?: string;
}

const SIZES = {
  sm: "h-[30px] min-w-[30px] px-[9px] rounded-[7px] text-small",
  screen: "h-[24px] min-w-[24px] px-[7px] rounded-[6px] text-[11px]",
  line: "h-[25px] min-w-[25px] px-[7px] rounded-[6px] text-[13px]",
  field: "h-[17px] min-w-[17px] px-[5px] rounded-[4px] text-[11px]",
};

/** The ×2 after a double tap, in its keys' type size. */
const MARK_SIZES = {
  sm: "text-small",
  screen: "text-[11px]",
  line: "text-[13px]",
  field: "text-[11px]",
};

/** A shortcut binding drawn as physical keycaps. */
export const Keycaps: React.FC<KeycapsProps> = ({
  binding,
  osType,
  size = "sm",
  pressed = false,
  partial = false,
  lift = false,
  className = "",
}) => {
  const labels = keycapLabels(binding, osType);
  // A flat grey key face with the label in the text color, no drop shadow.
  // Held down it inverts, while capturing it's dashed in the accent, and with
  // `lift` it brightens on hover.
  const state = pressed
    ? "bg-text text-canvas border-text"
    : partial
      ? "border-dashed bg-[var(--key)] text-text border-accent"
      : `bg-[var(--key)] text-text border-transparent ${
          lift
            ? "group-hover/keycaps:bg-[color-mix(in_srgb,var(--key),var(--text)_14%)] group-focus-visible/keycaps:bg-[color-mix(in_srgb,var(--key),var(--text)_14%)]"
            : ""
        }`;

  return (
    <span
      className={`inline-flex items-center ${size === "field" ? "gap-[3px]" : "gap-[4px]"} align-middle ${className}`}
      role="img"
      // Keys are pressed in one order in every language.
      dir="ltr"
      aria-label={keycapLabel(binding, osType)}
    >
      {labels.map((label, i) => (
        <span
          key={i}
          aria-hidden="true"
          className={`relative inline-flex items-center justify-center border font-display font-semibold leading-none select-none transition-[background-color,color] duration-[70ms] ease-out ${SIZES[size]} ${state}`}
        >
          {label}
        </span>
      ))}
      {/* Pressed twice: the mark sits on the keys' baseline, off the caps. */}
      {splitDoubleTap(binding).double && (
        <span
          aria-hidden="true"
          className={`font-display font-semibold leading-none text-ink-2 ${MARK_SIZES[size]}`}
        >
          {TWICE_MARK}
        </span>
      )}
    </span>
  );
};

const SLOT_SIZES = {
  sm: "h-[30px] min-w-[88px] px-[9px] rounded-[7px] text-small",
  line: "h-[25px] min-w-[64px] px-[8px] rounded-[6px] text-[13px]",
};

/** Placeholder key shown while a shortcut is being captured. */
export const KeySlot: React.FC<
  React.HTMLAttributes<HTMLSpanElement> & { size?: "sm" | "line" }
> = ({ size = "sm", className = "", children, ...rest }) => (
  <span
    aria-hidden={children ? undefined : true}
    {...rest}
    className={`inline-flex items-center justify-center whitespace-nowrap border border-dashed border-plum-pick font-display font-semibold leading-none text-ink-2 animate-key-slot motion-reduce:animate-none ${SLOT_SIZES[size]} ${className}`}
  >
    {children}
  </span>
);

/** The instruction while capturing: modifiers alone still need a key. */
export const captureHintKey = (partial: string) =>
  isOnlyModifiers(bindingKeys(partial))
    ? "onboarding.demo.addKey"
    : "onboarding.demo.pressKeys";

/** While capturing: the keys pressed so far, dashed, or an empty slot before any. */
export const CapturedKeys: React.FC<{
  partial: string;
  osType: OSType;
  size?: "sm" | "line";
  /** On the keys and the slot alike. */
  className?: string;
  keysClassName?: string;
  slotClassName?: string;
  /** Words in the empty slot, announced. */
  slotLabel?: string;
}> = ({
  partial,
  osType,
  size = "sm",
  className = "",
  keysClassName = "",
  slotClassName = "",
  slotLabel,
}) =>
  bindingKeys(partial).length ? (
    <Keycaps
      binding={partial}
      osType={osType}
      size={size}
      partial
      className={`${className} ${keysClassName}`}
    />
  ) : (
    <KeySlot
      size={size}
      role={slotLabel ? "status" : undefined}
      className={`${className} ${slotClassName}`}
    >
      {slotLabel}
    </KeySlot>
  );
