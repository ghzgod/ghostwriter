import React from "react";
import type { WordPriority } from "@/bindings";

const COUNT: Record<WordPriority, number> = { high: 3, medium: 2, low: 1 };

/** Where each mark stands across the 24-unit icon grid, by how many there are. */
const COLUMNS: Record<number, readonly number[]> = {
  1: [12],
  2: [9, 15],
  3: [6, 12, 18],
};

/**
 * Exclamation marks, as macOS Reminders shows priority: one for Low, two for
 * Medium, three for High. Drawn on the 24-unit grid so it sits at the same
 * 16px as every other icon.
 */
export const PriorityMarks: React.FC<{ level: WordPriority }> = ({ level }) => (
  <svg
    width="16"
    height="16"
    viewBox="0 0 24 24"
    fill="currentColor"
    aria-hidden="true"
    data-priority={level}
    className="text-text"
  >
    {COLUMNS[COUNT[level]].map((x) => (
      <g key={x}>
        <rect x={x - 1.25} y="3.5" width="2.5" height="12" rx="1.25" />
        <circle cx={x} cy="19.25" r="1.6" />
      </g>
    ))}
  </svg>
);
