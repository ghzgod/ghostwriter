import { describe, expect, test } from "bun:test";
import {
  matchesQuery,
  splitMatches,
  splitMatchesAcross,
  finalText,
  onlyOriginalMatches,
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

const marked = (text: string, query: string) =>
  splitMatches(text, query)
    .filter((part) => part.match)
    .map((part) => part.text);

describe("the backend's comparison rule", () => {
  test.each([
    ["ÉCOLE", "école"],
    ["МИР", "мир"],
    ["ALPHA", "alpha"],
    ["ΟΔΟΣ", "οδος"],
    ["οδος", "ΟΔΟΣ"],
    ["οδοσ", "οδος"],
    ["cafe\u0301", "caf\u00e9"],
    ["caf\u00e9", "CAFE\u0301"],
    ["\u0130stanbul", "i\u0307stanbul"],
    ["\u0130STANBUL", "\u0130stanbul"],
    ["a 100%_\\ sure", "%_\\"],
  ])("%p is found by %p, and marked", (text, query) => {
    expect(matchesQuery(text, query)).toBe(true);
    expect(marked(text, query).length).toBeGreaterThan(0);
    expect(
      splitMatches(text, query)
        .map((part) => part.text)
        .join(""),
    ).toBe(text);
  });

  test("wildcards match nothing but themselves", () => {
    expect(matchesQuery("alpha", "%")).toBe(false);
    expect(matchesQuery("alpha", "a_p")).toBe(false);
  });

  test("dotted and dotless i stay apart", () => {
    expect(matchesQuery("d\u0131\u015f", "dis")).toBe(false);
  });

  test("marks map back when folding changes the length", () => {
    expect(marked("A cafe\u0301 here", "caf\u00e9")).toEqual(["cafe\u0301"]);
    expect(marked("\u0130zmir then", "then")).toEqual(["then"]);
    expect(marked("\u0130zmir", "zm")).toEqual(["zm"]);
  });

  test("never splits a combined character", () => {
    expect(marked("\u0130zmir", "i")).toEqual(["\u0130", "i"]);
    expect(marked("cafe\u0301", "cafe")).toEqual([]);
    expect(marked("x\u0301y", "x")).toEqual(["x\u0301"]);
  });
});

describe("the text a row shows", () => {
  const proofread = {
    transcription_text: "um the blue one",
    post_processed_text: "The blue one.",
  };
  test("is the proofread one, else the transcription", () => {
    expect(finalText(proofread)).toBe("The blue one.");
    // Every word deleted in the Ghost Bar is not the same as no proofreading.
    expect(
      finalText({ transcription_text: "raw", post_processed_text: "" }),
    ).toBe("");
    expect(
      finalText({ transcription_text: "raw", post_processed_text: null }),
    ).toBe("raw");
  });
  test("turns to the original when only that matches the search", () => {
    expect(onlyOriginalMatches(proofread, "um the")).toBe(true);
    expect(onlyOriginalMatches(proofread, "blue")).toBe(false);
    expect(onlyOriginalMatches(proofread, "")).toBe(false);
  });
});

describe("splitMatchesAcross", () => {
  test("marks a match that spans two pieces in both", () => {
    expect(
      splitMatchesAcross(["send the ", "zorblatt", " today"], "the zorb"),
    ).toEqual([
      [
        { text: "send ", match: false },
        { text: "the ", match: true },
      ],
      [
        { text: "zorb", match: true },
        { text: "latt", match: false },
      ],
      [{ text: " today", match: false }],
    ]);
  });

  test("keeps the pieces whole when nothing is searched", () => {
    expect(splitMatchesAcross(["send ", "zorblatt"], " ")).toEqual([
      [{ text: "send ", match: false }],
      [{ text: "zorblatt", match: false }],
    ]);
  });
});
