import React from "react";

interface RadioProps {
  checked: boolean;
  className?: string;
}

/** Decorative radio mark; the surrounding row owns the role and click. */
export const Radio: React.FC<RadioProps> = ({ checked, className = "" }) => (
  <span
    aria-hidden="true"
    className={`grid place-items-center shrink-0 size-4 rounded-full border-[1.5px] text-on-accent ${
      checked ? "border-accent-fill bg-accent-fill" : "border-edge"
    } ${className}`}
  >
    {checked && (
      <svg
        width="10"
        height="10"
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        strokeWidth="3"
        strokeLinecap="round"
        strokeLinejoin="round"
      >
        <path d="M5 12.5l4.5 4.5L19 7.5" />
      </svg>
    )}
  </span>
);
