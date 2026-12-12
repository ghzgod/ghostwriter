import React from "react";
import type { WordPriority } from "@/bindings";

const FILLED: Record<WordPriority, number> = { high: 3, medium: 2, low: 1 };

/** Bars of the signal glyph: x, top and height on the 24-unit icon grid. */
const BARS = [
  { x: 3, y: 14.25, h: 6.75 },
  { x: 9.75, y: 9, h: 12 },
  { x: 16.5, y: 3, h: 18 },
] as const;

/** Three bars: all filled for High, two for Medium, one for Low. */
export const PriorityBars: React.FC<{ level: WordPriority }> = ({ level }) => (
  <svg
    width="16"
    height="16"
    viewBox="0 0 24 24"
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
        width="4.5"
        height={bar.h}
        rx="1.125"
        opacity={i < FILLED[level] ? 1 : 0.25}
      />
    ))}
  </svg>
);
