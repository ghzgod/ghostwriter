/** How often a running app looks for a new version after a check that worked. */
export const RECHECK_MS = 6 * 60 * 60 * 1000;

/** Waits after one, two and three failed checks in a row. */
export const RETRY_MS = [2, 5, 15].map((minutes) => minutes * 60 * 1000);

/** A check that gets no answer in this long counts as failed. */
export const CHECK_TIMEOUT_MS = 30 * 1000;

/**
 * When to look again, given how many checks in a row have failed. A failed
 * check retries within minutes, so one bad answer from the release server
 * doesn't hide a new version for hours.
 */
export function nextCheckDelay(failuresInARow: number): number {
  if (failuresInARow <= 0) return RECHECK_MS;
  return RETRY_MS[failuresInARow - 1] ?? RECHECK_MS;
}
