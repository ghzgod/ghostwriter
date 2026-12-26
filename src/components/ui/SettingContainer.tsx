import React, { createContext, useId, useMemo } from "react";
import { InfoTooltip } from "./InfoTooltip";
import { ResetButton } from "./ResetButton";
import { useRowReset, type SettingPath } from "./settingsReset";
import { useTranslation } from "react-i18next";

/** The prop every settings row component takes from its page. */
export interface SettingRowProps {
  grouped?: boolean;
}

interface SettingContainerProps {
  title: string;
  description: string;
  children: React.ReactNode;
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
  status?: React.ReactNode;
  /**
   * A live line under the title, such as an update check's progress. The
   * explanation of what a row does is never shown here: it is `description`,
   * behind the info button.
   */
  statusLine?: string;
  /** "negative" shows the status line as an error. */
  statusTone?: "default" | "negative";
  /** Shown under the title and status line, such as a progress bar. */
  detail?: React.ReactNode;
  /**
   * The settings this row controls. A row that differs from its defaults shows
   * a reset arrow left of its control and takes part in its page's Restore
   * Defaults. Leave it off for anything that holds the user's own data.
   */
  settingKeys?: readonly SettingPath[];
  /** False when the row's control draws its own reset (a slider). */
  resetButton?: boolean;
  /** A leading glyph before the title (a 20px box), as the Models page rows have. */
  lead?: React.ReactNode;
}

/** The row's title, so a control inside can name itself after its setting. */
export const SettingTitleContext = createContext<{
  titleId: string;
  title: string;
} | null>(null);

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
 * One settings row: label on the left, the control on the right. 44px minimum,
 * 16px sides. What the row does is always behind an info button that shows on
 * hover or focus, a help tag as macOS has it, so rows stay as quiet as System
 * Settings' and every row explains itself the same way.
 */
export const SettingContainer: React.FC<SettingContainerProps> = ({
  title,
  description,
  children,
  grouped = false,
  layout = "horizontal",
  disabled = false,
  tooltipPosition = "top",
  grow = false,
  control = "fixed",
  status,
  statusLine,
  statusTone = "default",
  detail,
  settingKeys,
  resetButton = true,
  lead,
}) => {
  const { t } = useTranslation();
  const { isChanged, reset } = useRowReset(title, settingKeys);
  const titleId = useId();
  const named = useMemo(() => ({ titleId, title }), [titleId, title]);
  const info = description && (
    <span className="inline-flex opacity-0 transition-opacity duration-150 focus-within:opacity-100 group-hover/row:opacity-100">
      <InfoTooltip
        name={title}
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

  // The title, a live glyph and the info button share one line, centered on
  // each other.
  const heading = (
    <div className={`min-w-0${dim}`}>
      <div className="flex min-w-0 items-center gap-1.5">
        <h3 id={titleId} className="min-w-0 truncate text-sm font-normal">
          {title}
        </h3>
        {status && (
          <span
            className="inline-flex flex-none text-text2"
            data-testid="row-status"
          >
            {status}
          </span>
        )}
        {info}
      </div>
      {statusLine && (
        <p
          role="status"
          className={`mt-0.5 truncate text-xs ${statusTone === "negative" ? "text-neg" : "text-text2"}`}
        >
          {statusLine}
        </p>
      )}
      {detail}
    </div>
  );

  if (layout === "stacked") {
    return (
      <div data-row-size="free" className={`group/row px-4 py-2${frame}`}>
        <div className="mb-2">{heading}</div>
        <div className="w-full">
          <SettingTitleContext.Provider value={named}>
            {children}
          </SettingTitleContext.Provider>
        </div>
      </div>
    );
  }

  // One of the shared row sizes; only a row with a free-form detail block
  // keeps a minimum height.
  const size = detail ? "free" : statusLine ? "2" : "1";
  const sizeClass =
    size === "free" ? "min-h-11 py-2" : size === "2" ? "row-2" : "row-1";

  return (
    <div
      data-row-size={size}
      className={`group/row flex ${sizeClass} items-center justify-between gap-3 px-4${frame}`}
    >
      {lead}
      <div
        className={`${grow ? "shrink-0 max-w-2/3" : "min-w-0 flex-1"}${lead ? " -ms-1" : ""}`}
      >
        {heading}
      </div>
      <div
        className={
          grow
            ? "relative flex min-w-0 flex-1 items-center justify-end"
            : "relative flex shrink-0 items-center justify-end"
        }
      >
        {resetButton && isChanged && (
          // Hangs in the gap before the control, so the control never moves.
          <ResetButton
            onClick={() => void reset()}
            ariaLabel={t("common.resetSetting", { setting: title })}
            className="absolute end-full top-1/2 me-1 -translate-y-1/2"
            title={t("settings.restore.resetRow")}
          />
        )}
        <SettingTitleContext.Provider value={named}>
          {control === "fixed" && !grow ? (
            <TrailingControl>{children}</TrailingControl>
          ) : (
            children
          )}
        </SettingTitleContext.Provider>
      </div>
    </div>
  );
};
