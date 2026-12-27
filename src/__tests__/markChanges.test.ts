import { describe, expect, test } from "bun:test";
import {
  carryChanges,
  markChanges,
} from "../components/settings/history/markChanges";

describe("markChanges", () => {
  test("marks one whole-word occurrence per change", () => {
    const parts = markChanges("Ship Tauri, then Tauri again, not Tauris.", [
      { to: "Tauri" },
    ]);
    expect(parts.filter((p) => p.replaced).map((p) => p.text)).toEqual([
      "Tauri",
    ]);
    expect(parts.map((p) => p.text).join("")).toBe(
      "Ship Tauri, then Tauri again, not Tauris.",
    );
  });

  test("an underscore separates words, as where the change was counted", () => {
    const parts = markChanges("pre_green blue green", [{ to: "green", at: 1 }]);
    expect(parts).toEqual([
      { text: "pre_green blue ", replaced: false },
      { text: "green", replaced: true },
    ]);
  });

  test("a word that goes on in a mark is another word", () => {
    const parts = markChanges("C++, C# and R&D, then C.", [{ to: "C", at: 0 }]);
    expect(parts).toEqual([
      { text: "C++, C# and R&D, then ", replaced: false },
      { text: "C", replaced: true },
      { text: ".", replaced: false },
    ]);
  });

  test("two changes to the same word take separate occurrences", () => {
    const parts = markChanges("Tauri and Tauri", [
      { to: "Tauri" },
      { to: "Tauri" },
    ]);
    expect(parts.filter((p) => p.replaced)).toHaveLength(2);
  });

  test("no match leaves the text whole", () => {
    expect(markChanges("nothing here", [{ to: "PostgreSQL" }])).toEqual([
      { text: "nothing here", replaced: false },
    ]);
  });
});

describe("markChanges with a stored position", () => {
  test("marks the occurrence that was replaced", () => {
    expect(markChanges("Green then green", [{ to: "green", at: 1 }])).toEqual([
      { text: "Green then ", replaced: false },
      { text: "green", replaced: true },
    ]);
  });
});

describe("carryChanges", () => {
  test("keeps the replaced occurrence through punctuation", () => {
    expect(
      carryChanges("zorp then zorp", "Zorp, then zorp.", [
        { to: "zorp", at: 1 },
      ]),
    ).toEqual([{ to: "zorp", at: 1 }]);
  });

  test("follows the word when earlier text goes away", () => {
    expect(
      carryChanges("um zorp and then zorp", "And then zorp.", [
        { to: "zorp", at: 1 },
      ]),
    ).toEqual([{ to: "zorp", at: 0 }]);
  });

  test("draws no mark when the word could be either one", () => {
    expect(carryChanges("zorp zorp", "Zorp.", [{ to: "zorp", at: 1 }])).toEqual(
      [],
    );
    expect(
      carryChanges("vel zorp", "Vel quill.", [{ to: "zorp", at: 0 }]),
    ).toEqual([]);
    expect(carryChanges("zorp zorp", "zorp zorp!", [{ to: "zorp" }])).toEqual(
      [],
    );
  });
});
