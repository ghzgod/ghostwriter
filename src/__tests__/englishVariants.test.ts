import { describe, expect, test } from "bun:test";
import {
  getLanguage,
  languageName,
  searchLanguages,
  SPOKEN_LANGUAGES,
} from "@/lib/constants/languages";
import { languageFlag } from "@/lib/constants/languageFlags";

describe("English is picked as English (US) or English (UK)", () => {
  test("the picker offers both in place of plain English", () => {
    const codes = SPOKEN_LANGUAGES.map((l) => l.code);
    expect(codes).toContain("en-US");
    expect(codes).toContain("en-GB");
    expect(codes).not.toContain("en");
  });

  test("each is named with its region and has its own flag", () => {
    expect(languageName("en-US", "en")).toBe("English (US)");
    expect(languageName("en-GB", "en")).toBe("English (UK)");
    expect(getLanguage("en-GB").native).toBe("English (UK)");
    expect(languageFlag("en-GB")).not.toBeNull();
    expect(languageFlag("en-GB")).not.toBe(languageFlag("en-US"));
  });

  test("searching English, British or American finds them", () => {
    const find = (q: string) =>
      searchLanguages(q, "en", SPOKEN_LANGUAGES).map((l) => l.code);
    expect(find("english").slice(0, 2).sort()).toEqual(["en-GB", "en-US"]);
    expect(find("british")[0]).toBe("en-GB");
    expect(find("american")[0]).toBe("en-US");
  });
});
