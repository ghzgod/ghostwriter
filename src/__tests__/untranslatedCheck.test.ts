import { describe, expect, test } from "bun:test";
import {
  isUntranslated,
  parseSameAsEnglish,
  untranslatedKeys,
} from "../../scripts/untranslated-check";

describe("untranslated strings", () => {
  test("English is found whatever its capitals and punctuation", () => {
    expect(isUntranslated("de", "Choose Files", "Choose Files")).toBe(true);
    expect(isUntranslated("de", "Choose Files", "Choose files…")).toBe(true);
    expect(isUntranslated("de", "Choose Files", "Dateien auswählen")).toBe(
      false,
    );
  });

  test("an older English wording is found", () => {
    expect(isUntranslated("fr", "Open Log Folder", "Show logs in Finder")).toBe(
      true,
    );
    expect(isUntranslated("ru", "Open Log Folder", "Log folder")).toBe(true);
    expect(isUntranslated("ru", "Open Log Folder", "Папка Finder")).toBe(false);
  });

  test("placeholders and numbers alone need no translation", () => {
    expect(isUntranslated("ja", "{{percent}}%", "{{percent}}%")).toBe(false);
    expect(isUntranslated("ja", "911", "911")).toBe(false);
  });

  test("the list allows a key everywhere or in named languages", () => {
    const allowed = parseSameAsEnglish("# names\na\nb de nl\n");
    const english = { a: "Whisper", b: "Demo", c: "Save" };
    expect(untranslatedKeys("de", english, english, allowed)).toEqual(["c"]);
    expect(untranslatedKeys("fr", english, english, allowed)).toEqual([
      "b",
      "c",
    ]);
  });
});
