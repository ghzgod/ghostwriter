import { describe, expect, test } from "bun:test";
import en from "../i18n/locales/en/translation.json";
import { revealKeys } from "../lib/utils/fileManager";

const text = (key: string) =>
  (en.common as Record<string, string>)[key.replace("common.", "")];

describe("the label for showing a file", () => {
  test.each([
    ["macos", "Show in Finder"],
    ["windows", "Show in File Explorer"],
    ["linux", "Show in Folder"],
    ["unknown", "Show in Folder"],
  ] as const)("on %s reads %s", (os, label) => {
    expect(text(revealKeys(os).label)).toBe(label);
  });

  test("names the model, and Finder only on macOS", () => {
    for (const os of ["macos", "windows", "linux"] as const) {
      const named = text(revealKeys(os).named);
      expect(named).toContain("{{name}}");
      expect(named.includes("Finder")).toBe(os === "macos");
    }
  });

  test("folders read the same everywhere", () => {
    expect(en.common.openFolder).toBe("Open Folder");
  });
});
