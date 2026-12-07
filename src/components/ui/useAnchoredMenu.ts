import { useEffect, useLayoutEffect, type RefObject } from "react";

/** Space kept between a menu and the window edge. */
const MARGIN = 8;
/** Space between a drop-down menu and its button. */
const GAP = 4;

/**
 * Places a menu drawn in a portal (`fixed`, outside any scrolling pane) next
 * to its button, the way macOS does, and closes it on a press elsewhere, a
 * scroll, or a resize.
 *
 * - "popup": a pop-up button's menu. Its top edge is level with the
 *   button's top edge, kept inside the window, and it scrolls inside the
 *   room it gets.
 * - "drop": a menu with a search field. It opens below the button, or above
 *   when there's more room there, and scrolls inside the room it gets. Its
 *   far edge lines up with the button's, or its start edge with `edge`.
 *
 * The menu starts with the `invisible` class; placing it makes it visible.
 */
/**
 * How long after opening a scroll still counts as the opening itself: a click
 * focuses the button, and if the pane has to scroll to show all of it, that
 * scroll lands a frame after the menu mounts.
 */
const SETTLE_MS = 150;

type Mode = "popup" | "drop";

function place(
  anchor: HTMLElement,
  menu: HTMLElement,
  mode: Mode,
  edge: "far" | "start",
) {
  const a = anchor.getBoundingClientRect();
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  const rtl = getComputedStyle(anchor).direction === "rtl";
  const s = menu.style;
  s.top = "";
  s.bottom = "";
  if (mode === "popup") s.minWidth = `${a.width + 8}px`;

  const width = menu.offsetWidth;
  // A pop-up's options line up with the button's text; a drop-down's edge
  // lines up with the button's far edge, or its start edge when asked.
  const start =
    mode === "popup"
      ? rtl
        ? a.right + 4 - width
        : a.left - 4
      : edge === "start"
        ? rtl
          ? a.right + 4 - width
          : a.left - 4
        : rtl
          ? a.left
          : a.right - width;
  s.left = `${Math.min(Math.max(MARGIN, start), vw - MARGIN - width)}px`;

  const natural = menu.scrollHeight;
  if (mode === "popup") {
    const room = vh - 2 * MARGIN;
    const height = Math.min(natural, room);
    s.maxHeight = `${room}px`;
    s.top = `${Math.min(Math.max(MARGIN, a.top), vh - MARGIN - height)}px`;
  } else {
    const below = vh - a.bottom - GAP - MARGIN;
    const above = a.top - GAP - MARGIN;
    if (natural <= below || below >= above) {
      s.top = `${a.bottom + GAP}px`;
      s.maxHeight = `${below}px`;
    } else {
      // Pinned by its bottom edge, so a search that shortens it stays put.
      s.bottom = `${vh - a.top + GAP}px`;
      s.maxHeight = `${above}px`;
    }
  }
  s.visibility = "visible";
}

export function useAnchoredMenu(
  open: boolean,
  anchorRef: RefObject<HTMLElement | null>,
  menuRef: RefObject<HTMLElement | null>,
  onClose: () => void,
  mode: Mode,
  edge: "far" | "start" = "far",
) {
  useLayoutEffect(() => {
    const anchor = anchorRef.current;
    const menu = menuRef.current;
    if (!open || !anchor || !menu) return;
    place(anchor, menu, mode, edge);
  }, [open, anchorRef, menuRef, mode, edge]);

  useEffect(() => {
    if (!open) return;
    const inside = (target: EventTarget | null) =>
      target instanceof Node &&
      (anchorRef.current?.contains(target) ||
        menuRef.current?.contains(target));
    const onPress = (e: PointerEvent) => {
      if (!inside(e.target)) onClose();
    };
    const opened = performance.now();
    const onScroll = (e: Event) => {
      if (inside(e.target)) return;
      const anchor = anchorRef.current;
      const menu = menuRef.current;
      if (performance.now() - opened < SETTLE_MS && anchor && menu) {
        place(anchor, menu, mode, edge);
      } else {
        onClose();
      }
    };
    document.addEventListener("pointerdown", onPress);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onClose);
    return () => {
      document.removeEventListener("pointerdown", onPress);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onClose);
    };
  }, [open, anchorRef, menuRef, onClose, mode, edge]);
}
