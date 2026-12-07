import { describe, expect, test } from "bun:test";
import { formatCount, formatVersion, timeSaved } from "../lib/utils/usage";

describe("formatCount", () => {
  test("groups digits by locale", () => {
    expect(formatCount(12480, "en")).toBe("12,480");
    expect(formatCount(12480, "de")).toBe("12.480");
  });
  test("falls back to English for an unknown language tag", () => {
    expect(formatCount(1500, "not a tag")).toBe("1,500");
  });
});

describe("timeSaved", () => {
  test("typing time minus speech time, in hours and minutes", () => {
    // 8000 words at 40 wpm = 200 min; 20 min of speech leaves 180 min.
    expect(timeSaved(8000, 20 * 60_000)).toEqual({ hours: 3, minutes: 0 });
    expect(timeSaved(12480, 105 * 60_000)).toEqual({ hours: 3, minutes: 27 });
  });
  test("never goes below zero", () => {
    expect(timeSaved(40, 10 * 60_000)).toEqual({ hours: 0, minutes: 0 });
  });
  test("under a minute is zero", () => {
    expect(timeSaved(39, 0)).toEqual({ hours: 0, minutes: 0 });
    expect(timeSaved(0, 0)).toEqual({ hours: 0, minutes: 0 });
  });
  test("whole minutes only", () => {
    expect(timeSaved(1800, 0)).toEqual({ hours: 0, minutes: 45 });
  });
});

describe("formatVersion", () => {
  test("a pre-release reads as words", () => {
    expect(formatVersion("2.0.0-beta.1")).toBe("2.0 beta 1");
  });
  test("a zero patch is dropped", () => {
    expect(formatVersion("2.1.0")).toBe("2.1");
  });
  test("a patch release keeps all three parts", () => {
    expect(formatVersion("2.1.3")).toBe("2.1.3");
  });
  test("non-versions pass through", () => {
    expect(formatVersion("dev")).toBe("dev");
    expect(formatVersion("")).toBe("");
  });
});
