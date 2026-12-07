import { useEffect, useRef, type FC } from "react";
import { useTranslation } from "react-i18next";
import type { PillState } from "./useDemoLoop";

const BAR_COUNT = 9;
const FROZEN_HEIGHTS = [5, 9, 14, 18, 12, 16, 10, 7, 4];

/** Voice-like level in 0..1 for second `s` of a recording. */
const voiceLevel = (s: number) => {
  const syllable = Math.max(
    0,
    Math.sin(s * 9.1) * 0.5 +
      Math.sin(s * 3.7 + 1) * 0.35 +
      (Math.random() - 0.3) * 0.35,
  );
  return Math.min(1, 0.12 + syllable * 0.95);
};

/** Drives the bar heights directly on the DOM nodes, one frame at a time. */
const useMeterBars = (state: PillState, frozen: boolean) => {
  const bars = useRef<(HTMLElement | null)[]>([]);
  useEffect(() => {
    const paint = (height: (i: number) => number) =>
      bars.current.forEach((el, i) => {
        if (el) el.style.height = `${height(i)}px`;
      });
    if (state !== "rec") return paint(() => 3);
    if (frozen) return paint((i) => FROZEN_HEIGHTS[i]);
    const started = performance.now();
    let frame = 0;
    const tick = (now: number) => {
      const level = voiceLevel((now - started) / 1000);
      paint((i) => {
        const arch = 0.35 + 0.65 * Math.sin(((i + 0.5) / BAR_COUNT) * Math.PI);
        const jitter = 0.65 + Math.random() * 0.35;
        return Math.max(3, level * arch * jitter * 18);
      });
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [state, frozen]);
  return (index: number) => (el: HTMLElement | null) => {
    bars.current[index] = el;
  };
};

const CloseDot: FC = () => (
  <span className="flex items-center justify-self-end">
    <span className="grid size-[22px] place-items-center rounded-full bg-line text-[14px] leading-none text-ink-3">
      ×
    </span>
  </span>
);

/** The overlay's compact pill, drawn at full size inside the laptop. */
export const DemoPill: FC<{ state: PillState; still: boolean }> = ({
  state,
  still,
}) => {
  const { t } = useTranslation();
  const barRef = useMeterBars(state, still);
  return (
    <div className="dm-pill" data-state={state} aria-hidden="true">
      <div className="relative h-[40px] flex-none">
        <span className="dm-layer dm-layer-rec">
          <span className="flex ps-[5px]">
            <span className="dm-dot" />
          </span>
          <span className="flex h-[18px] items-center gap-[3px] pe-[8px]">
            {Array.from({ length: BAR_COUNT }, (_, i) => (
              <i
                key={i}
                ref={barRef(i)}
                className="h-[3px] w-[4px] rounded-[2px] bg-logo-primary transition-[height] duration-[80ms] ease-linear"
              />
            ))}
          </span>
          <CloseDot />
        </span>
        <span className="dm-layer dm-layer-work">
          <span className="flex ps-[5px]">
            <span className="dm-spinner" />
          </span>
          <span className="whitespace-nowrap px-[8px] text-ink-2">
            {t("overlay.transcribing")}
          </span>
          <CloseDot />
        </span>
      </div>
    </div>
  );
};
