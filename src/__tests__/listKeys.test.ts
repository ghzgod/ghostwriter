import { describe, expect, test } from "bun:test";
import { moveIndex, typeAheadIndex } from "../components/ui/listKeys";

describe("moveIndex", () => {
  const off = [true, false, true, false, false, true];

  test("skips disabled entries and stops at the ends", () => {
    expect(moveIndex(off, 1, "ArrowDown")).toBe(3);
    expect(moveIndex(off, 3, "ArrowUp")).toBe(1);
    expect(moveIndex(off, 4, "ArrowDown")).toBe(4);
    expect(moveIndex(off, 1, "ArrowUp")).toBe(1);
  });

  test("Home and End land on enabled entries", () => {
    expect(moveIndex(off, 3, "Home")).toBe(1);
    expect(moveIndex(off, 3, "End")).toBe(4);
  });

  test("with nothing focused, the arrows take an end", () => {
    expect(moveIndex(off, -1, "ArrowDown")).toBe(1);
    expect(moveIndex(off, -1, "ArrowUp")).toBe(4);
    expect(moveIndex([true, true], -1, "End")).toBe(-1);
  });
});

describe("typeAheadIndex", () => {
  const labels = ["Apple", "Banana", "Blueberry", "Cherry", "Blackberry"];
  const off = [false, false, false, false, true];

  test("one letter cycles, skipping disabled entries", () => {
    expect(typeAheadIndex(labels, off, 0, "b")).toBe(1);
    expect(typeAheadIndex(labels, off, 1, "b")).toBe(2);
    expect(typeAheadIndex(labels, off, 2, "bb")).toBe(1);
  });

  test("more letters narrow down, staying while still matching", () => {
    expect(typeAheadIndex(labels, off, 1, "bl")).toBe(2);
    expect(typeAheadIndex(labels, off, 2, "blu")).toBe(2);
  });

  test("no match moves nothing", () => {
    expect(typeAheadIndex(labels, off, 0, "z")).toBe(-1);
    expect(typeAheadIndex(labels, off, 0, "blac")).toBe(-1);
  });
});
