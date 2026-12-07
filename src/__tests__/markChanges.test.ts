import { describe, expect, test } from "bun:test";
import { markChanges } from "../components/settings/history/markChanges";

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
