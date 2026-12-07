import React from "react";

interface InputProps extends React.InputHTMLAttributes<HTMLInputElement> {
  variant?: "default" | "compact";
}

/** A 24px field: canvas fill, 1px edge, 5px radius, accent focus ring. */
export const Input: React.FC<InputProps> = ({
  className = "",
  variant = "default",
  disabled,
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
      className={`${baseClasses} ${interactiveClasses} ${className}`}
      disabled={disabled}
      {...props}
    />
  );
};
