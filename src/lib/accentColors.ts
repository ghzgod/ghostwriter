/**
 * The accent is the system's, so any color can come up, from pale yellow to
 * gray. These pick what goes with it so the words stay readable.
 */

export type Rgb = [number, number, number];

/** WCAG's floor for normal-size text. */
export const MIN_CONTRAST = 4.5;
/** What small words on a tint aim for: the screen rounds the tint's layers, and
 * that takes a little contrast away. */
const SMALL_WORDS_CONTRAST = 4.65;
/** Below this, darkening the fill enough for white would change its color. */
const WHITE_FITS = 3;

const WHITE: Rgb = [255, 255, 255];
const BLACK: Rgb = [0, 0, 0];
/** `--light-text`, also the dark words on a pale accent. */
const INK: Rgb = [29, 29, 31];

export function luminance(color: Rgb): number {
  const [r, g, b] = color.map((channel) => {
    const c = channel / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrast(a: Rgb, b: Rgb): number {
  const [low, high] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (high + 0.05) / (low + 0.05);
}

const mix = (from: Rgb, to: Rgb, amount: number): Rgb =>
  from.map((c, i) => Math.round(c + (to[i] - c) * amount)) as Rgb;

/** `color` moved toward `goal` only as far as it takes to read on `other`. */
function moveUntilReadable(
  color: Rgb,
  goal: Rgb,
  other: Rgb,
  least = MIN_CONTRAST,
): Rgb {
  for (let step = 0; step < 100; step++) {
    const moved = mix(color, goal, step / 100);
    if (contrast(moved, other) >= least) return moved;
  }
  return goal;
}

/**
 * The fill of a selected row or main button, and the words on it: white on the
 * accent, slightly darker where needed, or dark words on a pale accent.
 */
export function accentFill(accent: Rgb): { fill: Rgb; on: Rgb } {
  if (contrast(accent, WHITE) < WHITE_FITS) return { fill: accent, on: INK };
  return { fill: moveUntilReadable(accent, BLACK, WHITE), on: WHITE };
}

/**
 * The accent as small words, pulled toward the text color until they read on
 * every one of `backgrounds`.
 */
export function accentText(accent: Rgb, text: Rgb, backgrounds: Rgb[]): Rgb {
  return backgrounds.reduce(
    (color, background) =>
      moveUntilReadable(color, text, background, SMALL_WORDS_CONTRAST),
    accent,
  );
}

/** Reads a computed `rgb()`, `rgba()` or `color(srgb ...)` value. */
export function parseComputedColor(value: string): Rgb | null {
  const parts = value.match(/-?\d*\.?\d+(?:e-?\d+)?/gi)?.map(Number);
  if (!parts || parts.length < 3) return null;
  const scale = value.startsWith("color(srgb ")
    ? 255
    : value.startsWith("rgb")
      ? 1
      : null;
  if (scale === null) return null;
  return parts
    .slice(0, 3)
    .map((c) => Math.min(255, Math.max(0, Math.round(c * scale)))) as Rgb;
}

export const toCss = (color: Rgb): string => `rgb(${color.join(" ")})`;
