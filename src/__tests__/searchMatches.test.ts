import { describe, expect, test } from "bun:test";
import {
  matchesQuery,
  splitMatches,
} from "../components/settings/history/searchMatches";

describe("splitMatches", () => {
  test("marks every match, ignoring case", () => {
    expect(splitMatches("Milk and milk", "MILK")).toEqual([
      { text: "Milk", match: true },
      { text: " and ", match: false },
      { text: "milk", match: true },
    ]);
  });

  test("takes the query literally", () => {
    expect(splitMatches("50% off", "50%")).toEqual([
      { text: "50%", match: true },
      { text: " off", match: false },
    ]);
    expect(splitMatches("a.b", ".")).toEqual([
      { text: "a", match: false },
      { text: ".", match: true },
      { text: "b", match: false },
    ]);
  });

  test("a blank query or no match leaves the text whole", () => {
    expect(splitMatches("hello", "  ")).toEqual([
      { text: "hello", match: false },
    ]);
    expect(splitMatches("hello", "xyz")).toEqual([
      { text: "hello", match: false },
    ]);
  });
});

describe("matchesQuery", () => {
  test("blank matches everything, otherwise a case-insensitive contains", () => {
    expect(matchesQuery("Send the Invoice", "")).toBe(true);
    expect(matchesQuery("Send the Invoice", "invoice")).toBe(true);
    expect(matchesQuery("Send the Invoice", "receipt")).toBe(false);
  });
});
