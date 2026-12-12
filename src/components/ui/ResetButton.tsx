import React from "react";
import { RotateCcw } from "lucide-react";

interface ResetButtonProps {
  onClick: () => void;
  disabled?: boolean;
  className?: string;
  ariaLabel?: string;
  title?: string;
  children?: React.ReactNode;
}

export const ResetButton: React.FC<ResetButtonProps> = React.memo(
  ({
    onClick,
    disabled = false,
    className = "",
    ariaLabel,
    title,
    children,
  }) => (
    <button
      type="button"
      aria-label={ariaLabel}
      title={title}
      className={`grid size-6 place-items-center rounded-[5px] transition-colors duration-150 ${
        disabled
          ? "opacity-50 cursor-not-allowed text-muted"
          : "hover:bg-hover hover:cursor-pointer text-text2 hover:text-text"
      } ${className}`}
      onClick={onClick}
      disabled={disabled}
    >
      {children ?? <RotateCcw size={16} aria-hidden="true" />}
    </button>
  ),
);
