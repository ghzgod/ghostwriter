import React from "react";
import type { WordPriority } from "@/bindings";

const FILLED: Record<WordPriority, number> = { high: 3, medium: 2, low: 1 };

/** Bars of the signal glyph: x, top and height in a 16 by 16 box. */
const BARS = [
  { x: 2, y: 9.5, h: 4.5 },
  { x: 6.5, y: 6, h: 8 },
  { x: 11, y: 2, h: 12 },
] as const;

/** Three bars: all filled for High, two for Medium, one for Low. */
export const PriorityBars: React.FC<{ level: WordPriority }> = ({ level }) => (
  <svg
    width="16"
    height="16"
    viewBox="0 0 16 16"
    fill="currentColor"
    aria-hidden="true"
    data-priority={level}
    className="text-text"
  >
    {BARS.map((bar, i) => (
      <rect
        key={bar.x}
        x={bar.x}
        y={bar.y}
        width="3"
        height={bar.h}
        rx="0.75"
        opacity={i < FILLED[level] ? 1 : 0.25}
      />
    ))}
  </svg>
);
