import { flushSync } from "react-dom";
import { TransitionLane } from "./viewTransitions";

/**
 * Demo and Try it share a zoom: the drawn laptop screen grows into the real
 * one. The CSS names exist only while html carries data-sflow.
 */
export type ScreenMove = "in" | "out";

const lane = new TransitionLane();

const PUSH_VARS = ["--sf-ox", "--sf-oy", "--sf-x", "--sf-y", "--sf-s"] as const;

const boxOf = (selector: string): DOMRect | undefined =>
  document.querySelector(selector)?.getBoundingClientRect();

const centre = (r: DOMRect) => ({
  x: r.left + r.width / 2,
  y: r.top + r.height / 2,
});

/** Writes the vars that carry the drawn screen onto the real one. */
const aim = (
  laptop: DOMRect | undefined,
  from: DOMRect | undefined,
  to: DOMRect | undefined,
) => {
  if (!laptop || !from || !to || !from.width) return;
  const origin = centre(from);
  const target = centre(to);
  const values: Record<(typeof PUSH_VARS)[number], string> = {
    "--sf-ox": `${origin.x - laptop.left}px`,
    "--sf-oy": `${origin.y - laptop.top}px`,
    "--sf-x": `${target.x - origin.x}px`,
    "--sf-y": `${target.y - origin.y}px`,
    "--sf-s": `${to.width / from.width}`,
  };
  for (const name of PUSH_VARS)
    document.documentElement.style.setProperty(name, values[name]);
};

export const moveScreens = (kind: ScreenMove, update: () => void) => {
  if (!lane.available) return update();
  lane.cancel();
  const root = document.documentElement;
  root.dataset.sflow = kind;
  const before = {
    laptop: boxOf(".demo-laptop"),
    drawn: boxOf(".demo-screen"),
    real: boxOf(".try-screen"),
  };
  const mutate = () => {
    flushSync(update);
    if (kind === "in") aim(before.laptop, before.drawn, boxOf(".try-screen"));
    else aim(boxOf(".demo-laptop"), boxOf(".demo-screen"), before.real);
  };
  const settled = () => {
    delete root.dataset.sflow;
    PUSH_VARS.forEach((name) => root.style.removeProperty(name));
  };
  lane.run(mutate, settled);
};
