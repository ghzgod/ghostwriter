import { describe, expect, test } from "bun:test";
import {
  accentFill,
  accentText,
  contrast,
  MIN_CONTRAST,
  parseComputedColor,
  type Rgb,
} from "@/lib/accentColors";

// The macOS accents in light and dark, and a few a Windows or Linux user may pick.
const ACCENTS: Record<string, Rgb> = {
  blue: [0, 122, 255],
  blueDark: [10, 132, 255],
  purple: [175, 82, 222],
  pink: [255, 45, 85],
  red: [255, 59, 48],
  orange: [255, 149, 0],
  yellow: [255, 204, 0],
  green: [40, 205, 65],
  graphite: [142, 142, 147],
  paleYellow: [255, 245, 170],
  navy: [0, 20, 90],
  black: [0, 0, 0],
  white: [255, 255, 255],
};
const WHITE: Rgb = [255, 255, 255];

describe("accent colors", () => {
  test.each(Object.entries(ACCENTS))("words read on %s", (_, accent) => {
    const { fill, on } = accentFill(accent);
    expect(contrast(fill, on)).toBeGreaterThanOrEqual(MIN_CONTRAST);
  });

  test.each(Object.entries(ACCENTS))("words in %s read", (_, accent) => {
    const light: [Rgb, Rgb] = [
      [29, 29, 31],
      [239, 239, 239],
    ];
    const dark: [Rgb, Rgb] = [
      [245, 245, 247],
      [58, 58, 61],
    ];
    for (const [text, row] of [light, dark]) {
      // The row, and a chip tinted with the accent on it.
      const chip = row.map((c, i) =>
        Math.round(c + (accent[i] - c) * 0.14),
      ) as Rgb;
      const words = accentText(accent, text, [row, chip]);
      for (const background of [row, chip]) {
        expect(contrast(words, background)).toBeGreaterThanOrEqual(
          MIN_CONTRAST,
        );
      }
    }
  });

  test("blue keeps white words and stays close to the system's blue", () => {
    const { fill, on } = accentFill(ACCENTS.blue);
    expect(on).toEqual(WHITE);
    expect(fill[2]).toBeGreaterThan(225);
  });

  test("a pale accent keeps its color and gets dark words", () => {
    const { fill, on } = accentFill(ACCENTS.yellow);
    expect(fill).toEqual(ACCENTS.yellow);
    expect(on).not.toEqual(WHITE);
  });

  test("an accent that already reads is left alone", () => {
    expect(accentFill(ACCENTS.navy).fill).toEqual(ACCENTS.navy);
  });

  test("computed colors are read in each form a browser gives", () => {
    expect(parseComputedColor("rgb(0, 122, 255)")).toEqual([0, 122, 255]);
    expect(parseComputedColor("rgba(0, 122, 255, 0.5)")).toEqual([0, 122, 255]);
    expect(parseComputedColor("color(srgb 0 0.5 1)")).toEqual([0, 128, 255]);
    expect(parseComputedColor("oklch(0.6 0.2 250)")).toBeNull();
  });
});
