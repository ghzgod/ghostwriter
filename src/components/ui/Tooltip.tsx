import React, {
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { createPortal } from "react-dom";
import { prefersReducedMotion } from "@/lib/utils/motion";

interface TooltipProps {
  /** A name over the line, for an icon with no words of its own. */
  title?: React.ReactNode;
  /** Nothing shows while this and the title are empty. */
  text: React.ReactNode;
  /** One element; it's described by the tooltip while the tooltip shows. */
  children: React.ReactElement<{ "aria-describedby"?: string }>;
  /** Where it goes when there's room; it flips when there isn't. */
  placement?: "above" | "below";
  /** Pressing shows it at once, for an element that only explains; otherwise a press hides it. */
  showOnPress?: boolean;
  className?: string;
}

const DELAY = 380;
const EDGE = 8;
const GAP = 8;
// The width a text gets that fits neither above nor below at its usual one.
const WIDE = 520;

// Once a tooltip has shown, the next one under the pointer shows at once, so
// running along a row of icons reads each without waiting again.
let lastHidden = 0;

/** Shows after a delay on hover, immediately on keyboard focus; flips sides when there's no room. */
export const Tooltip: React.FC<TooltipProps> = ({
  title,
  text,
  children,
  placement = "above",
  showOnPress = false,
  className = "",
}) => {
  const id = useId();
  const anchorRef = useRef<HTMLSpanElement>(null);
  const tipRef = useRef<HTMLDivElement>(null);
  const textRef = useRef<HTMLSpanElement>(null);
  const timer = useRef<number>(0);
  const [wanted, setOpen] = useState(false);
  const open = wanted && !!(title || text);
  const [place, setPlace] = useState<{
    top: number;
    left: number;
    arrow: number;
    below: boolean;
  } | null>(null);

  const show = (now = false) => {
    window.clearTimeout(timer.current);
    if (now || Date.now() - lastHidden < 600) setOpen(true);
    else timer.current = window.setTimeout(() => setOpen(true), DELAY);
  };
  const hide = () => {
    window.clearTimeout(timer.current);
    setOpen((was) => {
      if (was) lastHidden = Date.now();
      return false;
    });
    setPlace(null);
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLSpanElement>) => {
    if (
      event.key !== "Escape" ||
      !open ||
      event.defaultPrevented ||
      event.nativeEvent.isComposing ||
      event.nativeEvent.keyCode === 229
    )
      return;
    event.preventDefault();
    event.stopPropagation();
    hide();
  };

  useEffect(() => () => window.clearTimeout(timer.current), []);

  /** Puts the tooltip by its element and says whether it went below it. */
  const position = () => {
    const anchor = anchorRef.current;
    const tip = tipRef.current;
    const words = textRef.current;
    if (!anchor || !tip || !words) return null;
    const a = anchor.getBoundingClientRect();
    const above = a.top - GAP - EDGE;
    const under = window.innerHeight - EDGE - GAP - a.bottom;
    const room = Math.max(above, under);
    tip.style.maxWidth = "";
    words.style.cssText = "";
    if (tip.offsetHeight > room)
      tip.style.maxWidth = `${Math.min(WIDE, window.innerWidth - 2 * EDGE)}px`;
    // What fits at neither width ends in an ellipsis on its last whole line.
    if (tip.offsetHeight > room) {
      const line = parseFloat(getComputedStyle(words).lineHeight);
      const lines = Math.floor(
        (room - tip.offsetHeight + words.offsetHeight) / line,
      );
      words.style.cssText = `display:-webkit-box;-webkit-box-orient:vertical;overflow:hidden;-webkit-line-clamp:${Math.max(lines, 1)}`;
    }
    const w = tip.offsetWidth;
    const h = tip.offsetHeight;
    const below =
      h > above && h > under
        ? under >= above
        : placement === "below"
          ? h <= under
          : h > above;
    const center = a.left + a.width / 2;
    const left = Math.min(
      Math.max(center - w / 2, EDGE),
      window.innerWidth - w - EDGE,
    );
    setPlace({
      top: below ? a.bottom + GAP : a.top - GAP - h,
      left,
      arrow: Math.min(Math.max(center - left, 12), w - 12),
      below,
    });
    return below;
  };

  // Scrolling moves the element out from under its tooltip. One the keyboard
  // reached keeps it: reaching it is what scrolled the page.
  useEffect(() => {
    if (!open) return;
    const onScroll = () => {
      const anchor = anchorRef.current;
      const rect = anchor?.getBoundingClientRect();
      if (
        anchor?.querySelector(":focus-visible") &&
        rect &&
        rect.bottom > 0 &&
        rect.top < window.innerHeight
      )
        position();
      else hide();
    };
    window.addEventListener("scroll", onScroll, true);
    return () => window.removeEventListener("scroll", onScroll, true);
  }, [open, placement]);

  useLayoutEffect(() => {
    if (!open) return;
    const below = position();
    if (below !== null && !prefersReducedMotion())
      tipRef.current?.animate(
        [
          { opacity: 0, translate: `0 ${below ? -3 : 3}px` },
          { opacity: 1, translate: "0 0" },
        ],
        { duration: 160, easing: "cubic-bezier(0.22, 1, 0.36, 1)" },
      );
  }, [open, placement]);

  return (
    <span
      ref={anchorRef}
      className={`inline-grid ${className}`}
      onPointerEnter={(e) => e.pointerType === "mouse" && show()}
      onPointerLeave={hide}
      onPointerDown={() => (showOnPress ? show(true) : hide())}
      onFocus={(e) => e.target.matches(":focus-visible") && show(true)}
      onBlur={hide}
      onKeyDown={handleKeyDown}
    >
      {React.cloneElement(children, {
        "aria-describedby": open ? id : undefined,
      })}
      {open &&
        createPortal(
          <div
            ref={tipRef}
            id={id}
            role="tooltip"
            style={{
              top: place?.top ?? -9999,
              left: place?.left ?? -9999,
              visibility: place ? "visible" : "hidden",
            }}
            className="pointer-events-none fixed z-[9999] w-max max-w-[248px] rounded-[9px] bg-group px-[11px] py-[7px] text-start font-ui text-label leading-[17px] text-text shadow-[0_0_0_0.5px_var(--edge),0_8px_24px_rgba(0,0,0,0.28)]"
          >
            {title && <b className="block font-semibold">{title}</b>}
            {/* Block, not inline: WebKit applies a grid's margin in an inline span only
                after the entrance animation, so the tooltip grows onto its element. */}
            <span
              ref={textRef}
              className={`block ${title ? "opacity-75" : ""}`}
            >
              {text}
            </span>
            <span
              aria-hidden="true"
              style={{ left: place?.arrow ?? 0 }}
              className={`absolute size-[8px] -translate-x-1/2 rotate-45 rounded-[1.5px] bg-group ${
                place?.below
                  ? "-top-[3.5px] shadow-[-0.5px_-0.5px_0_0_var(--edge)]"
                  : "-bottom-[3.5px] shadow-[0.5px_0.5px_0_0_var(--edge)]"
              }`}
            />
          </div>,
          document.body,
        )}
    </span>
  );
};
