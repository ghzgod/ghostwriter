/** Where keyboard movement lands in a list whose disabled entries are skipped. */

export type MoveKey = "ArrowUp" | "ArrowDown" | "Home" | "End";

export const isMoveKey = (key: string): key is MoveKey =>
  key === "ArrowUp" || key === "ArrowDown" || key === "Home" || key === "End";

/** `from` is -1 when nothing is focused. The ends don't wrap. */
export const moveIndex = (
  disabled: boolean[],
  from: number,
  key: MoveKey,
): number => {
  const enabled = disabled.flatMap((off, i) => (off ? [] : [i]));
  if (enabled.length === 0) return from;
  const first = enabled[0];
  const last = enabled[enabled.length - 1];
  if (key === "Home") return first;
  if (key === "End") return last;
  if (from < 0) return key === "ArrowDown" ? first : last;
  if (key === "ArrowDown") return enabled.find((i) => i > from) ?? from;
  return [...enabled].reverse().find((i) => i < from) ?? from;
};

/**
 * The entry that typed letters jump to, or -1. One letter, even repeated,
 * cycles through the entries that start with it; more letters narrow down,
 * staying put while the current entry still matches.
 */
export const typeAheadIndex = (
  labels: string[],
  disabled: boolean[],
  from: number,
  typed: string,
): number => {
  const query = typed.toLocaleLowerCase();
  const repeated = [...query].every((c) => c === query[0]);
  const needle = repeated ? query[0] : query;
  const start = repeated ? from + 1 : Math.max(from, 0);
  for (let step = 0; step < labels.length; step++) {
    const i = (start + step) % labels.length;
    if (!disabled[i] && labels[i].trim().toLocaleLowerCase().startsWith(needle))
      return i;
  }
  return -1;
};
