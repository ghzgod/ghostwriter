/** Typing speed the "time saved" figure compares against, in words per minute. */
export const TYPING_WPM = 40;

/** Locale-formatted whole number, e.g. 12,480 in English. */
export function formatCount(n: number, language: string): string {
  const value = Math.max(0, Math.round(n));
  try {
    return new Intl.NumberFormat(language).format(value);
  } catch {
    return new Intl.NumberFormat("en").format(value);
  }
}

export interface TimeSaved {
  hours: number;
  minutes: number;
}

/**
 * Time saved by dictating: what typing the words would take, minus the time
 * spent speaking them, floored to whole minutes and never negative.
 */
export function timeSaved(words: number, speechMs: number): TimeSaved {
  const typingMin = Math.max(0, words) / TYPING_WPM;
  const speechMin = Math.max(0, speechMs) / 60_000;
  const total = Math.max(0, Math.floor(typingMin - speechMin));
  return { hours: Math.floor(total / 60), minutes: total % 60 };
}

/**
 * A release version for people: "2.0.0-beta.1" is "2.0 beta 1", "2.1.0" is
 * "2.1", "2.1.3" stays "2.1.3". Anything that is not a version is kept as is.
 */
export function formatVersion(version: string): string {
  const match = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+.*)?$/.exec(
    version.trim(),
  );
  if (!match) return version;
  const [, major, minor, patch, pre] = match;
  const core =
    patch === "0" ? `${major}.${minor}` : `${major}.${minor}.${patch}`;
  return pre ? `${core} ${pre.replace(/[.-]/g, " ")}` : core;
}
