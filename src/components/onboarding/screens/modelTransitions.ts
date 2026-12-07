import { flushSync } from "react-dom";
import { TransitionLane } from "../viewTransitions";

/**
 * Motion for the Model screen. Every model keeps one name per part across
 * layouts (mf-<id> plus a suffix), so the browser can tween each of them.
 */

const lane = new TransitionLane();
let delayRules: HTMLStyleElement | null = null;

const MAX_STAGGERED = 14;
const STAGGER_START_MS = 60;
const STAGGER_STEP_MS = 18;

const taggedIn = (root: ParentNode) =>
  Array.from(root.querySelectorAll<HTMLElement>("[data-vt]"));

/** Rows inside a scroller only move when fully in view. */
const isInView = (el: HTMLElement): boolean => {
  const row = el.closest<HTMLElement>("[data-vt-row]");
  const scroller = el.closest<HTMLElement>("[data-model-scroll]");
  if (!row || !scroller) return true;
  const frame = scroller.getBoundingClientRect();
  const box = row.getBoundingClientRect();
  return box.top >= frame.top - 1 && box.bottom <= frame.bottom + 1;
};

/** Gives each movable part its transition name; returns the named rows. */
const assignNames = (root: HTMLElement): HTMLElement[] => {
  const named: HTMLElement[] = [];
  for (const el of taggedIn(root)) {
    const movable = isInView(el);
    el.style.viewTransitionName = movable ? (el.dataset.vt ?? "") : "none";
    if (movable && el.hasAttribute("data-vt-row")) named.push(el);
  }
  return named;
};

const stripNames = (root: HTMLElement) => {
  for (const el of taggedIn(root)) el.style.viewTransitionName = "";
};

const currentRoot = () =>
  document.querySelector<HTMLElement>("[data-model-root]");

const staggerCss = (arrivals: HTMLElement[]) =>
  arrivals
    .slice(0, MAX_STAGGERED)
    .map((el, n) => {
      const selector = [el, ...taggedIn(el)]
        .map((part) => `::view-transition-new(${part.dataset.vt})`)
        .join(",");
      return `${selector}{animation-delay:${STAGGER_START_MS + n * STAGGER_STEP_MS}ms}`;
    })
    .join("\n");

export const moveModels = (root: HTMLElement | null, update: () => void) => {
  if (!root || !lane.available) return update();
  lane.cancel();
  const existing = new Set(assignNames(root).map((el) => el.dataset.vt));
  const html = document.documentElement;
  html.dataset.mflow = "";
  delayRules ??= document.head.appendChild(document.createElement("style"));
  const rules = delayRules;
  lane.run(
    () => {
      flushSync(update);
      const next = currentRoot();
      if (!next) return;
      const arrivals = assignNames(next).filter(
        (el) => !existing.has(el.dataset.vt),
      );
      rules.textContent = staggerCss(arrivals);
    },
    () => {
      delete html.dataset.mflow;
      rules.textContent = "";
      const next = currentRoot();
      if (next) stripNames(next);
    },
  );
};
