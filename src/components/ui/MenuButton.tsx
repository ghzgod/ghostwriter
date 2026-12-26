import React, { useId } from "react";
import { createPortal } from "react-dom";
import { popupHost, useListPopup } from "./useListPopup";
import {
  ITEM_CLASS,
  LIST_CLASS,
  ITEM_FOCUS_CLASS,
  WRAPPER_CLASS,
} from "./popupClasses";

export interface MenuItem {
  value: string;
  label: string;
  /** Says more than the label, such as what the command acts on. */
  ariaLabel?: string;
  disabled?: boolean;
}

interface MenuButtonProps {
  items: MenuItem[];
  onSelect: (value: string) => void;
  icon: React.ReactNode;
  ariaLabel: string;
}

/** A glyph button that opens a menu of commands, such as a row's actions. */
export const MenuButton: React.FC<MenuButtonProps> = ({
  items,
  onSelect,
  icon,
  ariaLabel,
}) => {
  const id = useId();
  const triggerId = `${id}-trigger`;
  const menuId = `${id}-menu`;
  const popup = useListPopup({ itemsKey: items.map((i) => i.value).join("|") });

  return (
    <div className={WRAPPER_CLASS} onKeyDown={popup.onKeyDown}>
      <button
        type="button"
        id={triggerId}
        ref={popup.triggerRef}
        title={ariaLabel}
        aria-label={ariaLabel}
        aria-expanded={popup.isOpen}
        aria-haspopup="menu"
        aria-controls={popup.isOpen ? menuId : undefined}
        onClick={popup.toggle}
        className="grid size-6 cursor-pointer place-items-center rounded-[5px] text-text2 transition-colors duration-150 hover:bg-hover hover:text-text focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent"
      >
        {icon}
      </button>
      {popup.shown &&
        createPortal(
          <div
            ref={popup.listRef}
            id={menuId}
            role="menu"
            aria-labelledby={triggerId}
            className={`${LIST_CLASS} w-max max-w-[320px]`}
          >
            {items.map((item) => (
              <button
                key={item.value}
                type="button"
                role="menuitem"
                tabIndex={-1}
                aria-label={item.ariaLabel}
                disabled={item.disabled}
                className={`${ITEM_CLASS} ${ITEM_FOCUS_CLASS} py-1.5 hover:bg-hover ${
                  item.disabled ? "opacity-50 cursor-not-allowed" : ""
                }`}
                onClick={() => popup.choose(() => onSelect(item.value))}
              >
                <span data-label="" className="min-w-0 flex-1">
                  <span className="block whitespace-normal break-words">
                    {item.label}
                  </span>
                </span>
              </button>
            ))}
          </div>,
          popupHost(popup.triggerRef.current),
        )}
    </div>
  );
};
