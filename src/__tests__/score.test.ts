import { describe, expect, test } from "bun:test";
import {
  accuracyScore,
  band,
  dots,
  letterFor,
  speedLevelFor,
  speedScore,
} from "@/lib/models/score";

describe("accuracyScore", () => {
  test("hits every breakpoint", () => {
    const points: [number, number][] = [
      [0, 10],
      [5, 8],
      [10, 6],
      [20, 4],
      [30, 2],
      [50, 0],
    ];
    for (const [error, score] of points)
      expect(accuracyScore(error)).toBe(score);
  });
  test("interpolates and rounds to one decimal", () => {
    expect(accuracyScore(4)).toBe(8.4);
    expect(accuracyScore(15)).toBe(5);
    expect(accuracyScore(1.234)).toBe(9.5);
  });
  test("clamps", () => {
    expect(accuracyScore(-3)).toBe(10);
    expect(accuracyScore(80)).toBe(0);
  });
});

describe("speedScore", () => {
  test("hits every breakpoint", () => {
    const points: [number, number][] = [
      [0, 10],
      [2, 8],
      [3.5, 6],
      [7.5, 4],
      [20, 2],
      [40, 0],
    ];
    for (const [wait, score] of points) expect(speedScore(wait)).toBe(score);
  });
  test("interpolates and clamps", () => {
    expect(speedScore(1)).toBe(9);
    expect(speedScore(1.2)).toBe(8.8);
    expect(speedScore(-1)).toBe(10);
    expect(speedScore(100)).toBe(0);
  });
});

describe("bands", () => {
  test("edges", () => {
    expect(band(10)).toBe("good");
    expect(band(8)).toBe("good");
    expect(band(7.9)).toBe("fair");
    expect(band(6)).toBe("fair");
    expect(band(5.9)).toBe("weak");
    expect(band(4)).toBe("weak");
    expect(band(3.9)).toBe("poor");
    expect(band(0)).toBe("poor");
  });
  test("dots round to five", () => {
    expect(dots(10)).toBe(5);
    expect(dots(8.4)).toBe(4);
    expect(dots(7.3)).toBe(4);
    expect(dots(3.6)).toBe(2);
    expect(dots(0)).toBe(0);
  });
  test("letters and speed levels follow the old cutoffs", () => {
    expect(letterFor(accuracyScore(4.9))).toBe("A");
    expect(letterFor(accuracyScore(9))).toBe("B");
    expect(letterFor(accuracyScore(19))).toBe("C");
    expect(letterFor(accuracyScore(25))).toBe("D");
    expect(letterFor(accuracyScore(45))).toBe("F");
    expect(speedLevelFor(speedScore(1))).toBe(4);
    expect(speedLevelFor(speedScore(3))).toBe(3);
    expect(speedLevelFor(speedScore(5))).toBe(2);
    expect(speedLevelFor(speedScore(10))).toBe(1);
    expect(speedLevelFor(speedScore(30))).toBe(0);
  });
});
