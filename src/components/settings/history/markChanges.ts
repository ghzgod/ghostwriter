import type { WordChange } from "@/bindings";

export interface TextPart {
  text: string;
  /** True for a word the dictionary put there. */
  replaced: boolean;
}

const escape = (word: string) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/**
 * Splits `text` into plain and replaced runs. Each change marks at most one
 * whole-word occurrence of what it was rewritten to, and no two overlap.
 */
export function markChanges(
  text: string,
  changes: readonly Pick<WordChange, "to">[],
): TextPart[] {
  const ranges: [number, number][] = [];
  for (const { to } of changes) {
    if (!to) continue;
    const pattern = new RegExp(
      `(?<![\\p{L}\\p{N}_])${escape(to)}(?![\\p{L}\\p{N}_])`,
      "gu",
    );
    for (const match of text.matchAll(pattern)) {
      const start = match.index;
      const end = start + match[0].length;
      if (ranges.some(([a, b]) => start < b && end > a)) continue;
      ranges.push([start, end]);
      break;
    }
  }
  ranges.sort((a, b) => a[0] - b[0]);

  const parts: TextPart[] = [];
  let at = 0;
  for (const [start, end] of ranges) {
    if (start > at)
      parts.push({ text: text.slice(at, start), replaced: false });
    parts.push({ text: text.slice(start, end), replaced: true });
    at = end;
  }
  if (at < text.length) parts.push({ text: text.slice(at), replaced: false });
  return parts;
}
