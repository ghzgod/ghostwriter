import { describe, expect, test } from "bun:test";
import {
  clampOpacity,
  overlayLook,
  parseHexColor,
} from "../overlay/overlayLook";

describe("overlayLook", () => {
  test("the default is today's dark card", () => {
    expect(overlayLook("#1c1c1e", 94)).toEqual({
      background: "rgba(28, 28, 30, 0.94)",
      solid: "rgb(28, 28, 30)",
      light: false,
    });
  });

  test("missing or invalid values fall back to the default", () => {
    const base = overlayLook("#1c1c1e", 94);
    expect(overlayLook(undefined, undefined)).toEqual(base);
    expect(overlayLook("blue", "x")).toEqual(base);
    expect(overlayLook("#fff", null)).toEqual(base);
  });

  test("paper is light and graphite, black and midnight are not", () => {
    expect(overlayLook("#f2f2f7", 60).light).toBe(true);
    expect(overlayLook("#F2F2F7", 60).background).toBe(
      "rgba(242, 242, 247, 0.6)",
    );
    for (const dark of [
      "#1c1c1e",
      "#000000",
      "#18223a",
      "#1b3326",
      "#2e1f36",
    ]) {
      expect(overlayLook(dark, 94).light).toBe(false);
    }
  });

  test("opacity is clamped to 40 through 100", () => {
    expect(clampOpacity(10)).toBe(40);
    expect(clampOpacity(250)).toBe(100);
    expect(clampOpacity(NaN)).toBe(94);
    expect(clampOpacity(60.4)).toBe(60);
  });

  test("only six-digit hex parses", () => {
    expect(parseHexColor("#1c1c1e")).toEqual([28, 28, 30]);
    expect(parseHexColor("#1c1c1")).toBeNull();
    expect(parseHexColor(5)).toBeNull();
  });
});
