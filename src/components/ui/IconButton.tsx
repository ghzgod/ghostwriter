import React from "react";

interface IconButtonProps {
  onClick: () => void;
  title: string;
  disabled?: boolean;
  active?: boolean;
  /** Colour of the glyph when active; the accent unless given. */
  activeClass?: string;
  className?: string;
  children: React.ReactNode;
}

/** A 24px borderless glyph button for row actions; the title is its name. */
export const IconButton: React.FC<IconButtonProps> = ({
  onClick,
  title,
  disabled,
  active,
  activeClass = "text-accent",
  className = "",
  children,
}) => (
  <button
    type="button"
    onClick={onClick}
    disabled={disabled}
    aria-label={title}
    className={`grid size-6 cursor-pointer place-items-center rounded-[5px] transition-colors duration-150 enabled:hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-40 ${
      active ? activeClass : "text-text2 enabled:hover:text-text"
    } ${className}`}
    title={title}
  >
    {children}
  </button>
);
