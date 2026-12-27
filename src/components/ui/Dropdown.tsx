import React, {
  useContext,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import { popupHost, useListPopup } from "./useListPopup";
import { GroupWidthsContext } from "./SettingsGroup";
import { SettingTitleContext } from "./SettingContainer";
import {
  ITEM_CLASS,
  ITEM_FOCUS_CLASS,
  LIST_CLASS,
  WRAPPER_CLASS,
} from "./popupClasses";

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
  /** A bare glyph button (a row's value) in place of the pop-up button; needs `ariaLabel`. */
  icon?: React.ReactNode;
  /** Names the button in place of its setting's title and value. */
  ariaLabel?: string;
  /** Fill the width the parent gives instead of fitting the longest option. */
  stretch?: boolean;
}

/** Pop-up button widths: the longest option plus chevron, kept between these. */
const MIN_WIDTH = 96;
const MAX_WIDTH = 260;
/** 8px padding and a 1px border each side, a 4px gap, the 16px chevron, and 1px of rounding room. */
const CHROME = 8 + 8 + 2 + 4 + 16 + 1;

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
  const { isOpen, shown, triggerRef, listRef, toggle, choose, onKeyDown } =
    useListPopup({
      disabled,
      itemsKey: options.map((o) => o.value).join("|"),
      onOpen,
    });
  // A button that shows its own text and holds no value, such as "Move To",
  // opens a menu of commands, not a list of values.
  const isMenu = selectedValue === null && triggerLabel != null;
  const popupRole = isMenu ? "menu" : "listbox";
  const itemRole = isMenu ? "menuitem" : "option";
  const setting = useContext(SettingTitleContext);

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

  // "Keep Recordings, Last 5": the setting's title, then what it's set to.
  const value =
    triggerLabel ??
    (selectedOption?.label || placeholder || t("common.choose"));
  const listId = `${id}-list`;
  const valueId = `${id}-value`;
  const composed =
    setting && typeof value === "string"
      ? t("common.settingValue", { setting: setting.title, value })
      : undefined;
  const name = ariaLabel ?? composed;
  const labelledBy =
    name === undefined && setting ? `${setting.titleId} ${valueId}` : undefined;

  return (
    <div
      className={`${WRAPPER_CLASS} ${icon ? "" : stretch ? "w-full" : "flex-none"} ${className}`}
      onKeyDown={onKeyDown}
    >
      {icon ? (
        <button
          type="button"
          ref={triggerRef}
          title={ariaLabel}
          aria-label={ariaLabel}
          aria-expanded={isOpen}
          aria-haspopup="listbox"
          aria-controls={shown ? listId : undefined}
          disabled={disabled}
          onClick={toggle}
          className="grid size-6 cursor-pointer place-items-center rounded-[5px] text-text2 transition-colors duration-150 enabled:hover:bg-hover enabled:hover:text-text focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-40"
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
          onClick={toggle}
          disabled={disabled}
          aria-expanded={isOpen}
          aria-haspopup={popupRole}
          aria-controls={shown ? listId : undefined}
          aria-label={name}
          aria-labelledby={labelledBy}
          // A name of its own replaces the text, so the value is read after it.
          aria-describedby={ariaLabel === undefined ? undefined : valueId}
        >
          <span id={valueId} dir="auto" className="min-w-0 flex-1 truncate">
            {value}
          </span>
          {/* The pop-up button's paired chevrons, as on macOS. */}
          <svg
            className="size-4 shrink-0 text-text2"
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
      {shown &&
        createPortal(
          <div
            ref={listRef}
            id={listId}
            role={popupRole}
            aria-label={ariaLabel ?? (setting ? undefined : placeholder)}
            aria-labelledby={
              ariaLabel === undefined ? setting?.titleId : undefined
            }
            className={`${LIST_CLASS} ${menuClassName ?? "w-max max-w-[320px]"}`}
          >
            {options.length === 0 ? (
              <div className="px-2 py-1.5 text-sm text-muted">
                {t("common.noOptionsFound")}
              </div>
            ) : (
              options.map((option, index) => {
                const isChosen = selectedValue === option.value;
                const optionId = `${id}-option-${index}`;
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
                      role={itemRole}
                      tabIndex={-1}
                      aria-selected={isMenu ? undefined : isChosen}
                      aria-labelledby={`${optionId}-label`}
                      aria-describedby={
                        option.description ? `${optionId}-about` : undefined
                      }
                      data-chosen={isChosen || undefined}
                      className={`${ITEM_CLASS} ${ITEM_FOCUS_CLASS} ${
                        option.description ? "py-2" : "py-1.5"
                      } ${isChosen ? chosen : hover} ${
                        option.disabled ? "opacity-50 cursor-not-allowed" : ""
                      }`}
                      onClick={() => choose(() => onSelect(option.value))}
                      disabled={option.disabled}
                    >
                      <span className="min-w-0 flex-1">
                        <span
                          id={`${optionId}-label`}
                          data-label=""
                          className={`block whitespace-normal break-words ${
                            isChosen ? "font-medium" : ""
                          }`}
                        >
                          {option.label}
                        </span>
                        {option.description && (
                          <span
                            id={`${optionId}-about`}
                            className="mt-0.5 block whitespace-normal text-xs font-normal text-text2"
                          >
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
          popupHost(triggerRef.current),
        )}
    </div>
  );
};
