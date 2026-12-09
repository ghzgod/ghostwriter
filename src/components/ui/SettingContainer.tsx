import React, { createContext } from "react";
import { InfoTooltip } from "./InfoTooltip";

/** The two props every settings row component takes from its page. */
export interface SettingRowProps {
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
}

interface SettingContainerProps {
  title: string;
  description: string;
  children: React.ReactNode;
  descriptionMode?: "inline" | "tooltip";
  grouped?: boolean;
  layout?: "horizontal" | "stacked";
  disabled?: boolean;
  tooltipPosition?: "top" | "bottom";
  /** Horizontal only: the control takes the row's free width, for content that fits itself to it. */
  grow?: boolean;
  /**
   * "fixed" (default) wraps the control in a content-sized, right-aligned slot.
   * "free" places the children as they are: toggles, sliders, and rows that
   * lay out several controls themselves.
   */
  control?: "fixed" | "free";
  /** A live state shown as a small glyph right after the title, such as the power source. It explains itself on hover. */
  status?: React.ReactNode /** "negative" shows an inline description as an error. */;
  descriptionTone?: "default" | "negative";
  /** Shown under an inline description, such as a progress bar. */
  detail?: React.ReactNode;
}

/** True inside a row's trailing control, where push buttons share widths. */
export const TrailingSlotContext = createContext(false);

/**
 * A trailing control that sizes to its content, right-aligned, as in macOS
 * System Settings. Two controls in one row sit 8px apart.
 */
export const TrailingControl: React.FC<{
  children: React.ReactNode;
  className?: string;
}> = ({ children, className = "" }) => (
  <div
    data-trailing-control=""
    className={`flex flex-none items-center justify-end gap-2 ${className}`}
  >
    <TrailingSlotContext.Provider value={true}>
      {children}
    </TrailingSlotContext.Provider>
  </div>
);

/**
 * One settings row: label (with a quiet caption under it when the description
 * is inline) on the left, the control on the right. 44px minimum, 16px sides.
 * A tooltip description sits behind an info button that shows on hover or
 * focus, so rows stay as quiet as System Settings'.
 */
export const SettingContainer: React.FC<SettingContainerProps> = ({
  title,
  description,
  children,
  descriptionMode = "tooltip",
  grouped = false,
  layout = "horizontal",
  disabled = false,
  tooltipPosition = "top",
  grow = false,
  control = "fixed",
  status,
  descriptionTone = "default",
  detail,
}) => {
  const info = (
    <span className="ms-1.5 inline-flex align-middle opacity-0 transition-opacity duration-150 focus-within:opacity-100 group-hover/row:opacity-100">
      <InfoTooltip
        text={description}
        placement={tooltipPosition === "bottom" ? "below" : "above"}
      />
    </span>
  );

  // Rows normally sit in a SettingsGroup; one on its own is a group of one.
  const frame = grouped
    ? ""
    : " rounded-[10px] bg-group shadow-[var(--group-shadow)]";
  const dim = disabled ? " opacity-50" : "";

  const heading = (
    <div className={`min-w-0${dim}`}>
      <h3 className="inline text-sm font-normal">{title}</h3>
      {status && (
        <span
          className="ms-1.5 inline-flex align-middle text-text2"
          data-testid="row-status"
        >
          {status}
        </span>
      )}
      {descriptionMode === "tooltip" && info}
      {descriptionMode === "inline" && description && (
        <p
          className={`mt-0.5 text-xs ${descriptionTone === "negative" ? "text-neg" : "text-text2"}`}
        >
          {description}
        </p>
      )}
      {detail}
    </div>
  );

  if (layout === "stacked") {
    return (
      <div className={`group/row px-4 py-2${frame}`}>
        <div className="mb-2">{heading}</div>
        <div className="w-full">{children}</div>
      </div>
    );
  }

  return (
    <div
      className={`group/row flex min-h-11 items-center justify-between gap-3 px-4 py-2${frame}`}
    >
      <div className={grow ? "shrink-0 max-w-2/3" : "min-w-0 flex-1"}>
        {heading}
      </div>
      <div
        className={
          grow
            ? "relative flex min-w-0 flex-1 items-center justify-end"
            : "relative flex shrink-0 items-center justify-end"
        }
      >
        {control === "fixed" && !grow ? (
          <TrailingControl>{children}</TrailingControl>
        ) : (
          children
        )}
      </div>
    </div>
  );
};
