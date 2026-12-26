import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { useAnchoredMenu } from "./useAnchoredMenu";
import { isMoveKey, moveIndex, typeAheadIndex } from "./listKeys";
import { isComposingKeyEvent } from "@/lib/utils/keyboard";

/** How long typed letters count as one word. */
const TYPE_AHEAD_MS = 500;

/** Which entry takes focus when the list opens from the keyboard. */
export type OpenFocus = "selected" | "last";

const itemsIn = (list: HTMLElement | null) =>
  Array.from(
    list?.querySelectorAll<HTMLButtonElement>(
      '[role="option"], [role="menuitem"]',
    ) ?? [],
  );

/** Focuses an entry and scrolls only the list, so nothing around it moves. */
const focusItem = (list: HTMLElement, item: HTMLElement) => {
  item.focus({ preventScroll: true });
  const l = list.getBoundingClientRect();
  const i = item.getBoundingClientRect();
  if (i.top < l.top) list.scrollTop -= l.top - i.top;
  else if (i.bottom > l.bottom) list.scrollTop += i.bottom - l.bottom;
};

const initialItem = (items: HTMLButtonElement[], focus: OpenFocus) => {
  const enabled = items.filter((item) => !item.disabled);
  if (focus === "last") return enabled[enabled.length - 1];
  return (
    enabled.find((item) => item.getAttribute("aria-selected") === "true") ??
    enabled[0]
  );
};

/**
 * The open state, placement, keyboard and focus of a button that opens a
 * list: a listbox of values or a menu of commands.
 */
export function useListPopup({
  disabled = false,
  itemsKey,
  onOpen,
}: {
  disabled?: boolean;
  /** Changes when the entries do, so a list filled late still takes focus. */
  itemsKey: string;
  onOpen?: () => void;
}) {
  const [isOpen, setIsOpen] = useState(false);
  const shown = isOpen && !disabled;
  const triggerRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const openFocus = useRef<OpenFocus | null>(null);
  const giveBack = useRef(false);
  const typed = useRef({ text: "", at: 0 });

  const focusTrigger = () => triggerRef.current?.focus({ preventScroll: true });

  // A scroll, resize or outside press can close the list while focus is in it.
  const close = useCallback(() => {
    if (listRef.current?.contains(document.activeElement))
      triggerRef.current?.focus({ preventScroll: true });
    setIsOpen(false);
  }, []);

  // Drawn outside the settings pane, so the pane never clips or scrolls it.
  useAnchoredMenu(shown, triggerRef, listRef, close, "popup");

  // Declared after the placement above: a hidden list can't take focus.
  useLayoutEffect(() => {
    const list = listRef.current;
    if (!shown || !list || !openFocus.current) return;
    if (list.contains(document.activeElement)) return;
    const item = initialItem(itemsIn(list), openFocus.current);
    if (item) focusItem(list, item);
  }, [shown, itemsKey]);

  // Saving a choice can disable the button for a moment, which drops focus.
  useEffect(() => {
    if (disabled || !giveBack.current) return;
    giveBack.current = false;
    if (document.activeElement === document.body) focusTrigger();
  }, [disabled]);

  // One Escape closes this layer only, wherever focus is: WebKit leaves it on
  // the page after a click. Capture runs before a dialog's own listener.
  useEffect(() => {
    if (!shown) return;
    const onEscape = (e: globalThis.KeyboardEvent) => {
      if (e.key !== "Escape" || isComposingKeyEvent(e)) return;
      e.preventDefault();
      e.stopPropagation();
      setIsOpen(false);
      focusTrigger();
    };
    window.addEventListener("keydown", onEscape, true);
    return () => window.removeEventListener("keydown", onEscape, true);
  }, [shown]);

  const open = (focus: OpenFocus | null) => {
    openFocus.current = focus;
    typed.current = { text: "", at: 0 };
    onOpen?.();
    setIsOpen(true);
  };

  /** A click with no pointer behind it (`detail` 0) came from the keyboard. */
  const toggle = (event: { detail: number }) => {
    if (disabled) return;
    if (isOpen) setIsOpen(false);
    else open(event.detail === 0 ? "selected" : null);
  };

  const choose = (action: () => void) => {
    setIsOpen(false);
    focusTrigger();
    giveBack.current = true;
    action();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (disabled || isComposingKeyEvent(event.nativeEvent)) return;
    const { key } = event;
    if (!isOpen) {
      if (key !== "ArrowDown" && key !== "ArrowUp") return;
      event.preventDefault();
      event.stopPropagation();
      open(key === "ArrowUp" ? "last" : "selected");
      return;
    }
    if (key === "Tab") {
      // Not prevented: the browser moves on from the button.
      focusTrigger();
      setIsOpen(false);
      return;
    }
    const list = listRef.current;
    if (!list || event.ctrlKey || event.metaKey || event.altKey) return;
    const items = itemsIn(list);
    const off = items.map((item) => item.disabled);
    const from = items.findIndex((item) => item === document.activeElement);
    let next = -1;
    if (isMoveKey(key)) {
      next =
        from < 0 && (key === "ArrowDown" || key === "ArrowUp")
          ? items.indexOf(initialItem(items, "selected"))
          : moveIndex(off, from, key);
    } else {
      const now = Date.now();
      const running =
        now - typed.current.at < TYPE_AHEAD_MS ? typed.current.text : "";
      // A space alone commits; inside a word it is part of the word.
      if (key.length !== 1 || (key === " " && !running)) return;
      typed.current = { text: running + key, at: now };
      next = typeAheadIndex(
        items.map(
          (item) =>
            (item.querySelector("[data-label]") ?? item).textContent ?? "",
        ),
        off,
        from,
        typed.current.text,
      );
    }
    event.preventDefault();
    event.stopPropagation();
    if (next >= 0 && items[next]) focusItem(list, items[next]);
  };

  return {
    isOpen,
    shown,
    triggerRef,
    listRef,
    toggle,
    choose,
    onKeyDown,
  };
}

/** A dialog holds its own lists, so they are part of it for focus and reading. */
export const popupHost = (trigger: HTMLElement | null): HTMLElement =>
  trigger?.closest<HTMLElement>('[role="dialog"]') ?? document.body;
