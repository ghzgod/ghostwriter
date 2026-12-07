import React, {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { Folder as FolderGlyph } from "lucide-react";
import { useTranslation } from "react-i18next";
import { useAnchoredMenu } from "../../ui/useAnchoredMenu";

const COLUMNS = 8;

/** The choices, each with its translation key under settings.dictionary.icons. */
export const FOLDER_ICONS = [
  ["💼", "briefcase"],
  ["🏠", "house"],
  ["💻", "laptop"],
  ["🧪", "testTube"],
  ["🔧", "wrench"],
  ["⚙", "gear"],
  ["🛠", "tools"],
  ["📈", "chartUp"],
  ["💰", "moneyBag"],
  ["🏦", "bank"],
  ["🧾", "receipt"],
  ["📊", "barChart"],
  ["👥", "people"],
  ["🙂", "smile"],
  ["❤", "heart"],
  ["⭐", "star"],
  ["🔥", "fire"],
  ["💡", "lightbulb"],
  ["📚", "books"],
  ["🎓", "graduationCap"],
  ["✏", "pencil"],
  ["📝", "memo"],
  ["🎵", "musicNote"],
  ["🎮", "gamepad"],
  ["🎬", "clapperboard"],
  ["📷", "camera"],
  ["✈", "airplane"],
  ["🚗", "car"],
  ["🌍", "globe"],
  ["🍳", "cooking"],
  ["☕", "coffee"],
  ["🏋", "weightlifter"],
  ["⚽", "soccerBall"],
  ["🐶", "dog"],
  ["🌱", "seedling"],
  ["🩺", "stethoscope"],
  ["⚖", "scales"],
  ["🔒", "lock"],
  ["🚀", "rocket"],
] as const;

/** Noto Emoji draws the flat glyph only when no variation selector asks for colour. */
const flat = (emoji: string) => emoji.replace(/\uFE0F/g, "");

const triggerClass =
  "grid size-5 shrink-0 cursor-pointer place-items-center rounded-[5px] text-text2 transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent";

/** The folder's icon button; it opens a grid of flat emoji to choose from. */
export const FolderIconPicker: React.FC<{
  name: string;
  icon: string | null | undefined;
  onIcon: (icon: string | null) => void;
}> = ({ name, icon, onIcon }) => {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const triggerRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const close = useCallback(() => setOpen(false), []);
  // The glyph button is small and sits near the pane's start, so the menu
  // opens from its start edge.
  useAnchoredMenu(open, triggerRef, menuRef, close, "drop", "start");

  const current = icon ? flat(icon) : null;
  const label = t("settings.dictionary.folderIcon", { name });
  const cells: { value: string | null; key: string }[] = [
    { value: null, key: "none" },
    ...FOLDER_ICONS.map(([value, key]) => ({ value, key })),
  ];
  const selectedIndex = Math.max(
    0,
    cells.findIndex((c) => c.value === current),
  );

  useEffect(() => {
    if (!open) return;
    menuRef.current
      ?.querySelectorAll<HTMLElement>("[role=option]")
      [selectedIndex]?.focus({ preventScroll: true });
  }, [open, selectedIndex]);

  const pick = (value: string | null) => {
    onIcon(value);
    close();
    triggerRef.current?.focus();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      close();
      triggerRef.current?.focus();
      return;
    }
    const step =
      e.key === "ArrowRight"
        ? 1
        : e.key === "ArrowLeft"
          ? -1
          : e.key === "ArrowDown"
            ? COLUMNS
            : e.key === "ArrowUp"
              ? -COLUMNS
              : 0;
    if (!step) return;
    e.preventDefault();
    const options = Array.from(
      menuRef.current?.querySelectorAll<HTMLElement>("[role=option]") ?? [],
    );
    const at = options.findIndex((o) => o === document.activeElement);
    const next = Math.min(Math.max(at + step, 0), options.length - 1);
    options[next]?.focus({ preventScroll: true });
  };

  return (
    <>
      <button
        type="button"
        ref={triggerRef}
        aria-label={label}
        title={label}
        aria-haspopup="dialog"
        aria-expanded={open}
        className={triggerClass}
        onClick={(e) => {
          e.stopPropagation();
          setOpen((o) => !o);
        }}
        onDoubleClick={(e) => e.stopPropagation()}
      >
        {current ? (
          <span
            aria-hidden="true"
            className="font-flat-emoji text-[14px] leading-none"
          >
            {current}
          </span>
        ) : (
          <FolderGlyph size={16} strokeWidth={1.75} aria-hidden="true" />
        )}
      </button>
      {open &&
        createPortal(
          <div
            ref={menuRef}
            role="dialog"
            aria-label={label}
            onKeyDown={onKeyDown}
            onClick={(e) => e.stopPropagation()}
            className="invisible fixed z-[60] w-[250px] overflow-y-auto overscroll-contain rounded-[10px] bg-group p-1.5 shadow-[0_0_0_0.5px_var(--edge),0_8px_24px_rgba(0,0,0,0.28)]"
          >
            <div
              role="listbox"
              aria-label={label}
              className="grid grid-cols-8 gap-0.5"
            >
              {cells.map((cell, i) => (
                <button
                  key={cell.key}
                  type="button"
                  role="option"
                  aria-selected={i === selectedIndex}
                  aria-label={t(
                    cell.value === null
                      ? "settings.dictionary.folderIconNone"
                      : `settings.dictionary.icons.${cell.key}`,
                  )}
                  tabIndex={i === selectedIndex ? 0 : -1}
                  className={`grid size-7 cursor-pointer place-items-center rounded-[5px] text-text transition-colors duration-150 hover:bg-hover focus:outline-hidden focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-accent ${
                    i === selectedIndex ? "ring-1 ring-accent ring-inset" : ""
                  }`}
                  onClick={() => pick(cell.value)}
                >
                  {cell.value === null ? (
                    <FolderGlyph
                      size={16}
                      strokeWidth={1.75}
                      className="text-text2"
                      aria-hidden="true"
                    />
                  ) : (
                    <span
                      aria-hidden="true"
                      className="font-flat-emoji text-[16px] leading-none"
                    >
                      {cell.value}
                    </span>
                  )}
                </button>
              ))}
            </div>
          </div>,
          document.body,
        )}
    </>
  );
};
