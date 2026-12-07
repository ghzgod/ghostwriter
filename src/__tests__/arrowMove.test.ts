import { describe, expect, test } from "bun:test";
import { arrowMove } from "@/overlay/overlayEdit";

describe("arrowMove", () => {
  test("left and right move one character", () => {
    expect(arrowMove("left")).toEqual({
      direction: "backward",
      granularity: "character",
    });
    expect(arrowMove("right")).toEqual({
      direction: "forward",
      granularity: "character",
    });
  });

  test("up and down move one line", () => {
    expect(arrowMove("up")).toEqual({
      direction: "backward",
      granularity: "line",
    });
    expect(arrowMove("down")).toEqual({
      direction: "forward",
      granularity: "line",
    });
  });

  test("DOM key names map the same way", () => {
    expect(arrowMove("ArrowLeft")).toEqual(arrowMove("left"));
    expect(arrowMove("ArrowDown")).toEqual(arrowMove("down"));
  });

  test("other keys are not arrows", () => {
    expect(arrowMove("Escape")).toBeNull();
    expect(arrowMove("a")).toBeNull();
  });
});
