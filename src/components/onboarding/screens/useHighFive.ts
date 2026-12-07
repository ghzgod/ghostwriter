import {
  useEffect,
  useLayoutEffect,
  useReducer,
  useRef,
  useState,
} from "react";
import type { OSType } from "@/lib/utils/keyboard";
import { prefersReducedMotion } from "@/lib/utils/motion";

/**
 * try, then (finale only) windup, five, fly into the tray icon, and set: the
 * All set screen with its panel.
 */
export type Stage = "try" | "windup" | "five" | "fly" | "set";
/** What started it: the last take, the High five button, or Skip. */
export type How = "auto" | "five" | "skip";

interface Phase {
  stage: Stage;
  how: How;
  /** The icon has caught the glove; not set on a relaunch. */
  caught: boolean;
  /** A swap happened, so the title fades; on arrival Demo's transition does. */
  swapped: boolean;
}

type Move =
  | { go: "begin"; by: How; instant: boolean }
  | { go: "stage"; to: Stage }
  | { go: "landed" }
  | { go: "reopen" };

const move = (phase: Phase, m: Move): Phase => {
  switch (m.go) {
    case "begin":
      if (phase.stage !== "try") return phase;
      return {
        ...phase,
        how: m.by,
        swapped: true,
        stage: m.instant ? "set" : m.by === "auto" ? "windup" : "five",
      };
    case "stage":
      return { ...phase, stage: m.to };
    case "landed":
      return { ...phase, caught: true, stage: "set" };
    case "reopen":
      return { ...phase, caught: false, stage: "try" };
  }
};

/** How long each timed stage lasts before the next one starts. */
const HOLD_MS = {
  windup: () => 950,
  five: (how: How) => (how === "skip" ? 220 : 260),
};
const FLIGHT_MS = 560;
/** Share of the flight after which the glove fades into the icon. */
const FADE_AT = 0.7;

const place = (x: number, y: number, scale: number) =>
  `translate(${x}px, ${y}px) scale(${scale})`;

const middleOf = (r: DOMRect): [number, number] => [
  r.left + r.width / 2,
  r.top + r.height / 2,
];

/** Macs fly straight up to the bar; elsewhere the glove hops, then drops. */
const flightFrames = (os: OSType, dx: number, dy: number, scale: number) => {
  const start = (easing: string) => ({
    easing,
    opacity: 1,
    transform: place(0, 0, 1),
  });
  const hop = {
    easing: "cubic-bezier(0.32, 0, 0.67, 0)",
    offset: 0.32,
    opacity: 1,
    transform: place(dx * 0.4, Math.min(dy, 0) - 40, 0.7),
  };
  const climb =
    os === "macos"
      ? [start("cubic-bezier(0.35, 0, 0.15, 1)")]
      : [start("cubic-bezier(0.33, 1, 0.68, 1)"), hop];
  return [
    ...climb,
    { opacity: 1, offset: FADE_AT },
    { opacity: 0, transform: place(dx, dy, scale) },
  ] as Keyframe[];
};

interface Options {
  os: OSType;
  /** Open directly on All set. */
  finished: boolean;
  /** The last take just finished the lesson. */
  finale: boolean;
  dismissResult: () => void;
  onArrive: () => void;
}

/** The staged move from Try it to All set. */
export const useHighFive = (opts: Options) => {
  const { os, finished, finale, dismissResult, onArrive } = opts;
  // Owned here once mounted: `finished` only says where a fresh mount opens.
  const [phase, step] = useReducer(move, {
    stage: finished ? "set" : "try",
    how: "five",
    caught: false,
    swapped: false,
  });
  const { stage, how } = phase;
  const glove = useRef<HTMLButtonElement>(null);
  const tray = useRef<HTMLSpanElement>(null);
  const screen = useRef<HTMLDivElement>(null);
  const [tail, setTail] = useState<number>();

  const start = (by: How) => {
    if (stage !== "try") return;
    const instant = prefersReducedMotion();
    step({ go: "begin", by, instant });
    if (instant) onArrive();
  };

  useEffect(() => {
    if (!finale) return;
    dismissResult();
    start("auto");
  }, [finale]);

  useEffect(() => {
    if (stage !== "windup" && stage !== "five") return;
    const ms = stage === "windup" ? HOLD_MS.windup() : HOLD_MS.five(how);
    const next: Stage = stage === "windup" ? "five" : "fly";
    const timer = setTimeout(() => step({ go: "stage", to: next }), ms);
    return () => clearTimeout(timer);
  }, [stage, how]);

  useLayoutEffect(() => {
    if (stage !== "fly") return;
    onArrive();
    const to = tray.current?.getBoundingClientRect();
    const el = glove.current;
    const from = el?.getBoundingClientRect();
    if (!el || !from || !to) return step({ go: "stage", to: "set" });
    const [fx, fy] = middleOf(from);
    const [tx, ty] = middleOf(to);
    const flight = el.animate(
      flightFrames(os, tx - fx, ty - fy, to.height / from.height),
      { duration: FLIGHT_MS, fill: "both" },
    );
    const landing = setTimeout(() => step({ go: "landed" }), FLIGHT_MS);
    return () => {
      clearTimeout(landing);
      flight.cancel();
    };
  }, [stage]);

  // The panel's tail points at the icon, wherever the bar puts it.
  useLayoutEffect(() => {
    const frame = screen.current;
    const icon = tray.current?.getBoundingClientRect();
    const box = frame?.getBoundingClientRect();
    if (stage !== "set" || !frame || !box || !icon) return;
    const iconX = icon.left + icon.width / 2;
    const rtl = document.documentElement.dir === "rtl";
    const gap = rtl ? iconX - box.left : box.right - iconX;
    const inset = getComputedStyle(frame).getPropertyValue("--tp-end");
    setTail(Math.max(24, gap - (parseFloat(inset) || 0)));
  }, [stage, os]);

  return {
    stage,
    how,
    caught: phase.caught,
    swapped: phase.swapped,
    tail,
    screen,
    tray,
    glove,
    start,
    reopen: () => step({ go: "reopen" }),
    moving: stage === "windup" || stage === "five" || stage === "fly",
    after: stage === "fly" || stage === "set",
    fived: (stage === "five" || stage === "fly") && how !== "skip",
  };
};
