import React, { useEffect, useId, useRef, useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Check, ChevronsUpDown } from "lucide-react";
import { SUPPORTED_LANGUAGES } from "@/i18n";
import { usePressAway } from "@/hooks/usePressAway";
import { cjkSubsetFont } from "@/lib/utils/cjkFont";
import { LanguageFlag } from "../shared/LanguageFlag";

type Entry = (typeof SUPPORTED_LANGUAGES)[number];

const LAST = SUPPORTED_LANGUAGES.length - 1;

type Move =
  | { to: number; typeahead?: boolean }
  | { choose: true }
  | { dismiss: true; swallow: boolean }
  | null;

/** What a key does to a menu whose highlight sits on `at`. */
const readKey = (e: React.KeyboardEvent, at: number): Move => {
  switch (e.key) {
    case "ArrowDown":
      return { to: Math.min(LAST, at + 1) };
    case "ArrowUp":
      return { to: Math.max(0, at - 1) };
    case "Home":
      return { to: 0 };
    case "End":
      return { to: LAST };
    case "Enter":
    case " ":
      return { choose: true };
    case "Escape":
      return { dismiss: true, swallow: true };
    case "Tab":
      return { dismiss: true, swallow: false };
  }
  const typed = e.key.length === 1 && !e.metaKey && !e.ctrlKey && !e.altKey;
  if (!typed) return null;
  const initial = e.key.toLocaleLowerCase();
  const total = SUPPORTED_LANGUAGES.length;
  for (let hop = 1; hop <= total; hop++) {
    const candidate = (at + hop) % total;
    const name = SUPPORTED_LANGUAGES[candidate].nativeName.toLocaleLowerCase();
    if (name.startsWith(initial)) return { to: candidate, typeahead: true };
  }
  return null;
};

interface RowProps {
  entry: Entry;
  slotId: string;
  chosen: boolean;
  lit: boolean;
  onHover: () => void;
  onPick: () => void;
}

const MenuRow: React.FC<RowProps> = ({
  entry,
  slotId,
  chosen,
  lit,
  onHover,
  onPick,
}) => (
  <div
    id={slotId}
    role="option"
    aria-selected={chosen}
    onPointerMove={onHover}
    onClick={onPick}
    className={`grid h-[34px] cursor-pointer grid-cols-[18px_minmax(0,1fr)] items-center gap-[8px] rounded-[8px] ps-[8px] pe-[10px] text-small ${lit ? "bg-wash" : ""}`}
  >
    <span className="grid place-items-center text-plum">
      {chosen && <Check size={15} strokeWidth={2.5} aria-hidden="true" />}
    </span>
    {/* The wrapping span keeps right-to-left names flush with the others. */}
    <span
      className={`flex min-w-0 items-center text-text ${chosen ? "font-semibold" : "font-medium"}`}
    >
      <LanguageFlag code={entry.code} />
      <bdi
        lang={entry.code}
        className={`truncate ${cjkSubsetFont(entry.nativeName) ?? ""}`}
      >
        {entry.nativeName}
      </bdi>
    </span>
  </div>
);

const MenusIn: React.FC<{ entry: Entry }> = ({ entry }) => (
  <span>
    <Trans
      i18nKey="onboarding.welcome.menusIn"
      values={{ language: entry.nativeName }}
      components={{
        b: (
          <b
            lang={entry.code}
            className={`font-semibold text-text ${cjkSubsetFont(entry.nativeName) ?? ""}`}
          />
        ),
      }}
    />
  </span>
);

interface AppLanguageMenuProps {
  onChange: (code: string) => void;
  /** Code of the language the menus are in. */
  value: string;
}

/** A hand-made language menu: Windows draws a native <select> popup in light colours. */
export const AppLanguageMenu = ({ value, onChange }: AppLanguageMenuProps) => {
  const { t } = useTranslation();
  const uid = useId();
  const [isOpen, setIsOpen] = useState(false);
  const [highlight, setHighlight] = useState(0);
  const wrapRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const popupRef = useRef<HTMLDivElement>(null);

  const found = SUPPORTED_LANGUAGES.findIndex((l) => l.code === value);
  const current = SUPPORTED_LANGUAGES[Math.max(0, found)];
  const rowId = (i: number) => `${uid}-${i}`;
  const label = t("onboarding.welcome.appLanguage");

  const openMenu = () => {
    setHighlight(Math.max(0, found));
    setIsOpen(true);
  };
  const closeMenu = (returnFocus = true) => {
    setIsOpen(false);
    if (returnFocus) buttonRef.current?.focus({ preventScroll: true });
  };
  const choose = (code: string) => {
    if (code !== value) onChange(code);
    closeMenu();
  };

  useEffect(() => {
    if (!isOpen) return;
    const popup = popupRef.current;
    popup?.focus({ preventScroll: true });
    popup
      ?.querySelector('[aria-selected="true"]')
      ?.scrollIntoView({ block: "center" });
  }, [isOpen]);

  useEffect(() => {
    if (isOpen)
      document
        .getElementById(rowId(highlight))
        ?.scrollIntoView({ block: "nearest" });
  }, [isOpen, highlight, uid]);

  usePressAway(isOpen, wrapRef, () => setIsOpen(false));

  const onPopupKey = (e: React.KeyboardEvent) => {
    const move = readKey(e, highlight);
    if (!move) return;
    const letsDefaultRun =
      ("typeahead" in move && move.typeahead) ||
      ("dismiss" in move && !move.swallow);
    if (!letsDefaultRun) e.preventDefault();
    if ("to" in move) setHighlight(move.to);
    else if ("choose" in move) choose(SUPPORTED_LANGUAGES[highlight].code);
    else closeMenu();
  };

  const onButtonKey = (e: React.KeyboardEvent) => {
    if (isOpen || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
    e.preventDefault();
    openMenu();
  };

  const buttonTone = isOpen ? "bg-wash text-text" : "text-ink-2";

  return (
    <div ref={wrapRef} className="relative -me-[8px] shrink-0">
      <button
        ref={buttonRef}
        type="button"
        title={label}
        aria-label={label}
        aria-haspopup="listbox"
        aria-expanded={isOpen}
        aria-controls={isOpen ? `${uid}-list` : undefined}
        onClick={() => (isOpen ? closeMenu() : openMenu())}
        onKeyDown={onButtonKey}
        className={`flex cursor-pointer items-center gap-[6px] rounded-lg px-[8px] py-[4px] text-small transition-colors hover:bg-wash hover:text-text focus:outline-hidden focus-visible:bg-wash focus-visible:text-text ${buttonTone}`}
      >
        <LanguageFlag code={current.code} flush />
        <MenusIn entry={current} />
        <ChevronsUpDown size={14} aria-hidden="true" />
      </button>

      {isOpen && (
        <div
          ref={popupRef}
          id={`${uid}-list`}
          role="listbox"
          tabIndex={-1}
          aria-label={label}
          aria-activedescendant={rowId(highlight)}
          onKeyDown={onPopupKey}
          className="absolute end-0 top-[calc(100%+6px)] z-50 max-h-[372px] w-[208px] origin-top-right animate-drop overflow-y-auto overscroll-contain rounded-card border border-line-strong bg-background p-[5px] shadow-[0_14px_36px_-10px_rgb(0_0_0/0.35),0_2px_6px_rgb(0_0_0/0.08)] outline-none rtl:origin-top-left"
        >
          {SUPPORTED_LANGUAGES.map((entry, i) => (
            <MenuRow
              key={entry.code}
              entry={entry}
              slotId={rowId(i)}
              chosen={entry.code === value}
              lit={i === highlight}
              onHover={() => setHighlight(i)}
              onPick={() => choose(entry.code)}
            />
          ))}
        </div>
      )}
    </div>
  );
};
