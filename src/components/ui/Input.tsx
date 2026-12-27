import React from "react";

interface InputProps extends React.InputHTMLAttributes<HTMLInputElement> {
  variant?: "default" | "compact";
  /** Leaves room for a button at the page's end of the field, whichever way
   * the typed text reads. */
  besideButton?: boolean;
  /** The same for an icon at the page's start of the field. */
  besideIcon?: boolean;
}

/** A 24px field: canvas fill, 1px edge, 5px radius, accent focus ring. */
export const Input: React.FC<InputProps> = ({
  className = "",
  variant = "default",
  disabled,
  besideButton = false,
  besideIcon = false,
  ...props
}) => {
  const baseClasses =
    "h-6 px-2 text-sm bg-[var(--field)] border-[0.5px] border-[var(--field-border)] shadow-[var(--field-shadow)] text-text rounded-[5px] text-start placeholder:text-text2 transition-colors duration-150";

  const interactiveClasses = disabled
    ? "opacity-50 cursor-not-allowed"
    : "focus:outline-hidden focus:border-accent focus:ring-2 focus:ring-[color-mix(in_srgb,var(--accent)_30%,transparent)]";

  return (
    <input
      data-variant={variant}
      // The typed text sets the direction; a placeholder follows the page.
      dir={props.value ? "auto" : undefined}
      className={`${baseClasses} ${besideButton ? "pr-8 [[dir=rtl]_&]:pr-2 [[dir=rtl]_&]:pl-8" : ""} ${besideIcon ? "pl-7 [[dir=rtl]_&]:pl-2 [[dir=rtl]_&]:pr-7" : ""} ${interactiveClasses} ${className}`}
      disabled={disabled}
      {...props}
    />
  );
};
