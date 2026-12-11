import React, {
  useCallback,
  useContext,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { useAnchoredMenu } from "./useAnchoredMenu";
import { GroupWidthsContext } from "./SettingsGroup";

export interface DropdownOption {
  value: string;
  label: React.ReactNode;
  description?: string;
  disabled?: boolean;
  /** Draws a separator line above the option, as a menu sets off an action
   *  ("New Folder…") from the choices before it. */
  separatorBefore?: boolean;
}

interface DropdownProps {
  options: DropdownOption[];
  className?: string;
  menuClassName?: string;
  selectedValue: string | null;
  onSelect: (value: string) => void;
  placeholder?: string;
  /** Closed-button text in place of the selected option's label. */
  triggerLabel?: React.ReactNode;
  disabled?: boolean;
  onOpen?: () => void;
  /** Highlight colour for hover and selection. */
  tone?: "brand" | "neutral";
  /** A bare glyph button (a row action) in place of the pop-up button; needs `ariaLabel`. */
  icon?: React.ReactNode;
  ariaLabel?: string;
  /** Fill the width the parent gives instead of fitting the longest option. */
  stretch?: boolean;
}

/** Pop-up button widths: the longest option plus chevron, kept between these. */
const MIN_WIDTH = 96;
const MAX_WIDTH = 260;
/** 8px padding and a 1px border each side, a 4px gap, the 12px chevron, and 1px of rounding room. */
const CHROME = 8 + 8 + 2 + 4 + 12 + 1;

export const Dropdown: React.FC<DropdownProps> = ({
  options,
  selectedValue,
  onSelect,
  className = "",
  menuClassName,
  placeholder,
  triggerLabel,
  disabled = false,
  onOpen,
  tone = "brand",
  icon,
  ariaLabel,
  stretch = false,
}) => {
  const { t } = useTranslation();
  const [isOpen, setIsOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const close = useCallback(() => setIsOpen(false), []);
  // Drawn outside the settings pane, so the pane never clips or scrolls it.
  useAnchoredMenu(isOpen && !disabled, triggerRef, menuRef, close, "popup");

  // Hover is a quiet fill everywhere; the chosen option gets a check, not a tint.
  const hover = "hover:bg-hover";
  const chosen = tone === "neutral" ? "bg-hover" : "";

  // The button is as wide as its longest option, so it keeps its width when the
  // choice changes. One hidden pass measures the labels, then it is removed.
  const sizeKey = [
    ...options.map(
      (o) => `${o.value}:${typeof o.label === "string" ? o.label : ""}`,
    ),
    typeof triggerLabel === "string" ? triggerLabel : "",
    placeholder ?? "",
  ].join("|");
  const [sized, setSized] = useState<{ key: string; width: number } | null>(
    null,
  );
  const sizerRef = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const sizer = sizerRef.current;
    if (!sizer || sized?.key === sizeKey) return;
    let widest = 0;
    for (const child of Array.from(sizer.children)) {
      widest = Math.max(widest, child.getBoundingClientRect().width);
    }
    setSized({
      key: sizeKey,
      width: Math.min(
        MAX_WIDTH,
        Math.max(MIN_WIDTH, Math.ceil(widest) + CHROME),
      ),
    });
  }, [sized, sizeKey]);
  // Near-equal pop-ups in one group line up on the larger width.
  const group = useContext(GroupWidthsContext);
  const report = group?.report;
  const id = useId();
  const own = icon || stretch ? null : (sized?.width ?? null);
  useLayoutEffect(() => {
    if (!report) return;
    report(id, own);
    return () => report(id, null);
  }, [report, id, own]);
  const drawn = own === null ? null : (group?.widthFor(own) ?? own);
  const measuring = !icon && !stretch && sized?.key !== sizeKey;

  const selectedOption = options.find(
    (option) => option.value === selectedValue,
  );

  const handleSelect = (value: string) => {
    onSelect(value);
    setIsOpen(false);
  };

  const handleToggle = () => {
    if (disabled) return;
    if (!isOpen) onOpen?.();
    setIsOpen(!isOpen);
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLDivElement>) => {
    if (event.key !== "Escape" || !isOpen || disabled) return;
    event.preventDefault();
    event.stopPropagation();
    setIsOpen(false);
    triggerRef.current?.focus();
  };

  return (
    <div
      className={`relative ${icon ? "" : stretch ? "w-full" : "flex-none"} ${className}`}
      onKeyDown={handleKeyDown}
    >
      {icon ? (
        <button
          type="button"
          ref={triggerRef}
          title={ariaLabel}
          aria-label={ariaLabel}
          aria-expanded={isOpen}
          aria-haspopup="menu"
          disabled={disabled}
          onClick={handleToggle}
          className="grid size-6 cursor-pointer place-items-center rounded-[5px] text-text2 transition-colors duration-150 hover:bg-hover hover:text-text focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-40"
        >
          {icon}
        </button>
      ) : (
        <button
          type="button"
          ref={triggerRef}
          data-value-control={stretch ? undefined : ""}
          style={
            stretch || drawn === null || measuring
              ? undefined
              : { width: drawn }
          }
          className={`flex h-6 max-w-full items-center gap-1 ${stretch ? "w-full" : ""} rounded-[5px] border border-transparent bg-[var(--control)] shadow-[var(--control-shadow)] px-2 text-sm text-text text-start transition-colors duration-150 focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-accent ${
            disabled
              ? "opacity-50 cursor-not-allowed"
              : "cursor-pointer hover:bg-[color-mix(in_srgb,var(--control),var(--text)_7%)]"
          }`}
          onClick={handleToggle}
          disabled={disabled}
          aria-expanded={isOpen}
          aria-haspopup="menu"
        >
          <span className="min-w-0 flex-1 truncate">
            {triggerLabel ??
              (selectedOption?.label || placeholder || t("common.choose"))}
          </span>
          {/* The pop-up button's paired chevrons, as on macOS. */}
          <svg
            className="size-3 shrink-0 text-text2"
            fill="none"
            stroke="currentColor"
            viewBox="0 0 24 24"
            aria-hidden="true"
          >
            <path
              strokeLinecap="round"
              strokeLinejoin="round"
              strokeWidth={2.25}
              d="M8 9.5l4-4 4 4M8 14.5l4 4 4-4"
            />
          </svg>
        </button>
      )}
      {measuring && (
        <span
          ref={sizerRef}
          aria-hidden="true"
          className="invisible pointer-events-none absolute start-0 top-0 flex flex-col items-start whitespace-nowrap text-sm"
        >
          {options.map((o) => (
            <span key={o.value} className="inline-flex">
              {o.label}
            </span>
          ))}
          {triggerLabel != null && (
            <span className="inline-flex">{triggerLabel}</span>
          )}
          <span className="inline-flex">
            {placeholder || t("common.choose")}
          </span>
        </span>
      )}
      {isOpen &&
        !disabled &&
        createPortal(
          <div
            ref={menuRef}
            className={`invisible fixed z-[60] overflow-y-auto overscroll-contain rounded-[10px] bg-group p-1 shadow-[0_0_0_0.5px_var(--edge),0_8px_24px_rgba(0,0,0,0.28)] ${
              menuClassName ?? "w-max max-w-[320px]"
            }`}
          >
            {options.length === 0 ? (
              <div className="px-2 py-1.5 text-sm text-muted">
                {t("common.noOptionsFound")}
              </div>
            ) : (
              options.map((option) => {
                const isChosen = selectedValue === option.value;
                return (
                  <React.Fragment key={option.value}>
                    {option.separatorBefore && (
                      <div
                        role="separator"
                        className="mx-2 my-1 h-px bg-edge"
                      />
                    )}
                    <button
                      type="button"
                      data-chosen={isChosen || undefined}
                      className={`flex w-full items-center gap-2 rounded-[5px] px-2 text-sm text-start transition-colors duration-150 ${
                        option.description ? "py-2" : "py-1.5"
                      } ${isChosen ? chosen : hover} ${
                        option.disabled ? "opacity-50 cursor-not-allowed" : ""
                      }`}
                      onClick={() => handleSelect(option.value)}
                      disabled={option.disabled}
                    >
                      <span className="min-w-0 flex-1">
                        <span
                          className={`block whitespace-normal break-words ${
                            isChosen ? "font-medium" : ""
                          }`}
                        >
                          {option.label}
                        </span>
                        {option.description && (
                          <span className="mt-0.5 block whitespace-normal text-xs font-normal text-text2">
                            {option.description}
                          </span>
                        )}
                      </span>
                      {isChosen && (
                        <svg
                          width="16"
                          height="16"
                          viewBox="0 0 24 24"
                          fill="none"
                          stroke="currentColor"
                          strokeWidth={2.2}
                          strokeLinecap="round"
                          strokeLinejoin="round"
                          aria-hidden="true"
                          className="shrink-0 text-accent"
                        >
                          <path d="M5 12.5l4.5 4.5L19 7.5" />
                        </svg>
                      )}
                    </button>
                  </React.Fragment>
                );
              })
            )}
          </div>,
          document.body,
        )}
    </div>
  );
};
