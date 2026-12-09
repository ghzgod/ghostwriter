import { describe, expect, test } from "bun:test";
import {
  nextCheckDelay,
  RECHECK_MS,
} from "../components/update-checker/schedule";

const MINUTE = 60 * 1000;

describe("nextCheckDelay", () => {
  test("a check that worked waits the full interval", () => {
    expect(nextCheckDelay(0)).toBe(RECHECK_MS);
  });

  test("failed checks retry in 2, 5, then 15 minutes", () => {
    expect(nextCheckDelay(1)).toBe(2 * MINUTE);
    expect(nextCheckDelay(2)).toBe(5 * MINUTE);
    expect(nextCheckDelay(3)).toBe(15 * MINUTE);
  });

  test("after three retries it goes back to the full interval", () => {
    expect(nextCheckDelay(4)).toBe(RECHECK_MS);
    expect(nextCheckDelay(40)).toBe(RECHECK_MS);
  });
});
