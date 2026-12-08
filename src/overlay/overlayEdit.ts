// The overlay's side of "edit the live text": which part of the newest preview
// is new speech beyond the text the user clicked into (mirrors `tail_start` in
// src-tauri/src/overlay_edit.rs, which does the same on the final decode), and
// the caret and keyboard handling of the edit box.

interface Word {
  key: string;
  start: number;
}

// Lowercase alphanumerics of each whitespace word; words with none are skipped.
function words(text: string): Word[] {
  const out: Word[] = [];
  for (const match of text.matchAll(/\S+/g)) {
    const key = match[0].replace(/[^\p{L}\p{N}]/gu, "").toLowerCase();
    if (key) out.push({ key, start: match.index });
  }
  return out;
}

/**
 * Offset in `text` where the speech beyond `base` begins: the start of word j,
 * where j minimises the word-level edit distance between all of `base`'s words
 * and the first j words of `text` (the larger j on a tie).
 */
export function tailStart(base: string, text: string): number {
  const baseWords = words(base);
  const textWords = words(text);
  const m = textWords.length;
  let row = Array.from({ length: m + 1 }, (_, j) => j);
  baseWords.forEach((baseWord, i) => {
    const next = [i + 1];
    for (let j = 1; j <= m; j++) {
      const cost = baseWord.key === textWords[j - 1].key ? 0 : 1;
      next[j] = Math.min(row[j - 1] + cost, row[j] + 1, next[j - 1] + 1);
    }
    row = next;
  });
  const best = Math.min(...row);
  const j = row.lastIndexOf(best);
  return textWords[j]?.start ?? text.length;
}

/** The new speech in `text` after the part `base` covered, trimmed. */
export function tailAfter(base: string, text: string): string {
  return text.slice(tailStart(base, text)).trim();
}

/** Where the caret goes in the edit: a character offset, or all text selected. */
export type CaretSpot = number | "all";

/** Puts the caret at `spot` in `el`'s text, clamped to its length. */
export function placeCaret(el: HTMLElement, spot: CaretSpot) {
  const range = document.createRange();
  const node = el.firstChild;
  if (spot === "all") {
    range.selectNodeContents(el);
  } else if (node) {
    range.setStart(node, Math.min(spot, node.textContent?.length ?? 0));
    range.collapse(true);
  } else {
    return;
  }
  const selection = window.getSelection();
  selection?.removeAllRanges();
  selection?.addRange(range);
}

/** An arrow the Ghost Bar edit box understands. */
export type EditArrow = "left" | "right" | "up" | "down";

/** The `Selection.modify` arguments that move the caret one step for `key`. */
export function arrowMove(key: string): {
  direction: "backward" | "forward";
  granularity: "character" | "line";
} | null {
  switch (key) {
    case "left":
    case "ArrowLeft":
      return { direction: "backward", granularity: "character" };
    case "right":
    case "ArrowRight":
      return { direction: "forward", granularity: "character" };
    case "up":
    case "ArrowUp":
      return { direction: "backward", granularity: "line" };
    case "down":
    case "ArrowDown":
      return { direction: "forward", granularity: "line" };
    default:
      return null;
  }
}

/** Moves the caret one step for arrow `key`; false when `key` is no arrow. */
export function moveCaret(key: string): boolean {
  const move = arrowMove(key);
  if (!move) return false;
  window.getSelection()?.modify("move", move.direction, move.granularity);
  return true;
}
