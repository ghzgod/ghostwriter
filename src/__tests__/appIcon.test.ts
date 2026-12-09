import { describe, expect, test } from "bun:test";
import { appIconColors } from "../components/icons/appIcon";

describe("appIconColors", () => {
  test("a dark tile gets a light ghost", () => {
    for (const tile of ["#2c2c2e", "#000000", "#18223a", "#0a84ff"]) {
      expect(appIconColors(tile, "rgb(10, 132, 255)")).toEqual({
        tile,
        ghost: "#f5f5f7",
        wave: "rgb(10, 132, 255)",
      });
    }
  });

  test("a light tile gets a dark ghost", () => {
    expect(appIconColors("#f2f2f7", "#0a84ff")).toEqual({
      tile: "#f2f2f7",
      ghost: "#1c1c1e",
      wave: "#0a84ff",
    });
  });

  test("an invalid tile falls back to graphite", () => {
    expect(appIconColors("blue").tile).toBe("#2c2c2e");
  });

  test("the tile is lowercased", () => {
    expect(appIconColors("#F2F2F7").tile).toBe("#f2f2f7");
  });
});
