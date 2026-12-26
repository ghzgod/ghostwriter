export interface MatchPart {
  text: string;
  /** True for a run that matches the search. */
  match: boolean;
}

// The backend's comparison rule, so live rows and highlights agree with what a
// reload returns. Not the locale's lowercasing, which differs by machine.
const fold = (text: string) =>
  text.normalize("NFC").toLowerCase().replace(/ς/g, "σ").normalize("NFC");

// Intl.Segmenter is newer than the configured TypeScript libraries.
const { Segmenter } = Intl as unknown as {
  Segmenter: new () => {
    segment: (text: string) => Iterable<{ segment: string }>;
  };
};
const segmenter = new Segmenter();

/**
 * Splits `text` into plain and matching runs for `query`, ignoring case. The
 * query is taken literally (no wildcards or regex) and a blank query matches
 * nothing. A run never ends inside a combined character.
 */
export function splitMatches(text: string, query: string): MatchPart[] {
  const needle = fold(query.trim());
  if (!needle) return [{ text, match: false }];
  // Folding can change the length, so remember where each character sits in
  // both the original and the folded text.
  let hay = "";
  let at = 0;
  const chars: { from: number; to: number; start: number; end: number }[] = [];
  for (const { segment } of segmenter.segment(text)) {
    const start = hay.length;
    hay += fold(segment);
    chars.push({ from: at, to: at + segment.length, start, end: hay.length });
    at += segment.length;
  }
  // Matching ranges of the original text.
  const ranges: { from: number; to: number }[] = [];
  let next = 0;
  for (
    let found = hay.indexOf(needle);
    found >= 0;
    found = hay.indexOf(needle, found + needle.length)
  ) {
    while (chars[next].end <= found) next += 1;
    let last = next;
    while (chars[last].end < found + needle.length) last += 1;
    const range = { from: chars[next].from, to: chars[last].to };
    const previous = ranges[ranges.length - 1];
    // Two matches can fall inside the same character.
    if (previous && range.from < previous.to) previous.to = range.to;
    else ranges.push(range);
  }
  const parts: MatchPart[] = [];
  let done = 0;
  for (const { from, to } of ranges) {
    if (from > done) parts.push({ text: text.slice(done, from), match: false });
    parts.push({ text: text.slice(from, to), match: true });
    done = to;
  }
  if (done < text.length) parts.push({ text: text.slice(done), match: false });
  return parts.length > 0 ? parts : [{ text, match: false }];
}

/** Whether `text` contains `query`, as the search does. */
export function matchesQuery(text: string, query: string): boolean {
  const needle = fold(query.trim());
  return !needle || fold(text).includes(needle);
}
