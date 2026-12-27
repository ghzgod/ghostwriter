import type { WordChange } from "@/bindings";

export interface TextPart {
  text: string;
  /** True for a word the dictionary put there. */
  replaced: boolean;
}

const escape = (word: string) => word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

// A word is letters and digits, as in history/words.rs; "_" separates words.
const LETTER = "[\\p{Alphabetic}\\p{N}]";
const WORD = new RegExp(`${LETTER}+`, "gu");
/** Past this many word pairs the alignment costs too much to draw a mark. */
const MAX_CELLS = 4_000_000;

// "C++", "C#" and "R&D" are other words than "C" and "R".
const occurrences = (text: string, to: string, flags: string) => [
  ...text.matchAll(
    new RegExp(`(?<!${LETTER}|&)${escape(to)}(?!${LETTER}|[+#&])`, flags),
  ),
];

/** `table[i][j]` is the common subsequence length of the first i and j words. */
const lcs = (a: string[], b: string[]) => {
  const table = [new Int32Array(b.length + 1)];
  for (let i = 1; i <= a.length; i++) {
    const row = new Int32Array(b.length + 1);
    for (let j = 1; j <= b.length; j++)
      row[j] =
        a[i - 1] === b[j - 1]
          ? table[i - 1][j - 1] + 1
          : Math.max(table[i - 1][j], row[j - 1]);
    table.push(row);
  }
  return table;
};

/**
 * Moves stored changes from the transcription to the proofread text. A change
 * is kept only when every best word alignment puts its words in the same
 * place; otherwise it is dropped, so no other word gets the mark.
 */
export function carryChanges(
  original: string,
  text: string,
  changes: readonly (Pick<WordChange, "to"> & Partial<WordChange>)[],
): { to: string; at: number }[] {
  if (changes.length === 0) return [];
  const before = [...original.matchAll(WORD)];
  const after = [...text.matchAll(WORD)];
  if (before.length * after.length > MAX_CELLS) return [];
  const a = before.map((m) => m[0].toLowerCase());
  const b = after.map((m) => m[0].toLowerCase());
  const head = lcs(a, b);
  const tail = lcs([...a].reverse(), [...b].reverse());
  const total = head[a.length][b.length];
  const rest = (i: number, j: number) => tail[a.length - i][b.length - j];

  // The one word of `text` that word `i` of the original must pair with.
  const partner = (i: number): number | null => {
    let found: number | null = null;
    for (let j = 0; j <= b.length; j++) {
      if (head[i][j] + rest(i + 1, j) === total) return null;
      if (j < b.length && a[i] === b[j]) {
        if (head[i][j] + 1 + rest(i + 1, j + 1) !== total) continue;
        if (found !== null) return null;
        found = j;
      }
    }
    return found;
  };

  return changes.flatMap(({ to, at }) => {
    if (!to) return [];
    const known = at !== null && at !== undefined;
    const matches = occurrences(original, to, known ? "giu" : "gu");
    if (!known && matches.length !== 1) return [];
    const match = matches[known ? at : 0];
    if (!match) return [];
    const end = match.index + match[0].length;
    const words = before.flatMap((word, i) =>
      word.index >= match.index && word.index < end ? [i] : [],
    );
    if (words.length === 0) return [];
    const paired = words.map(partner);
    const first = paired[0];
    if (first === null || paired.some((j, n) => j !== first + n)) return [];
    const offset = before[words[0]].index - match.index;
    const moved = occurrences(text, to, "giu").findIndex(
      (m) => m.index === after[first].index - offset,
    );
    return moved < 0 ? [] : [{ to, at: moved }];
  });
}

/**
 * Splits `text` into plain and replaced runs. Each change marks at most one
 * whole-word occurrence of what it was rewritten to, and no two overlap: the
 * one at `at` (counted ignoring case, as it was stored) when that is known,
 * else the first written exactly that way.
 */
export function markChanges(
  text: string,
  changes: readonly (Pick<WordChange, "to"> & Partial<WordChange>)[],
): TextPart[] {
  const ranges: [number, number][] = [];
  for (const { to, at } of changes) {
    if (!to) continue;
    const known = at !== null && at !== undefined;
    const matches = occurrences(text, to, known ? "giu" : "gu");
    for (const match of known ? matches.slice(at, at + 1) : matches) {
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
