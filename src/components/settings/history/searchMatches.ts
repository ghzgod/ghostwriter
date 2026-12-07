export interface MatchPart {
  text: string;
  /** True for a run that matches the search. */
  match: boolean;
}

/**
 * Splits `text` into plain and matching runs for `query`, ignoring case. The
 * query is taken literally (no wildcards or regex) and a blank query matches
 * nothing.
 */
export function splitMatches(text: string, query: string): MatchPart[] {
  const needle = query.trim().toLocaleLowerCase();
  if (!needle) return [{ text, match: false }];
  const hay = text.toLocaleLowerCase();
  // Lowercasing can change the length (a few letters expand); then the
  // offsets no longer line up, so show the text unmarked.
  if (hay.length !== text.length) return [{ text, match: false }];
  const parts: MatchPart[] = [];
  let at = 0;
  for (;;) {
    const found = hay.indexOf(needle, at);
    if (found < 0) break;
    if (found > at) parts.push({ text: text.slice(at, found), match: false });
    parts.push({ text: text.slice(found, found + needle.length), match: true });
    at = found + needle.length;
  }
  if (at < text.length) parts.push({ text: text.slice(at), match: false });
  return parts.length > 0 ? parts : [{ text, match: false }];
}

/** Whether `text` contains `query`, as the search does. */
export function matchesQuery(text: string, query: string): boolean {
  const needle = query.trim().toLocaleLowerCase();
  return !needle || text.toLocaleLowerCase().includes(needle);
}
