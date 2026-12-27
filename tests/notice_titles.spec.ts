import fs from "node:fs";
import path from "node:path";
import { test, expect } from "./test";

const locales = path.resolve("src/i18n/locales");
const codes = fs.readFileSync(path.resolve("src/lib/notices.ts"), "utf8");

/** The room the Ghost Bar has for a title (OVERLAY_WIDTH in overlay.rs). */
const ROOM = 215;

test("every notice title fits the Ghost Bar in every language", async ({
  page,
}) => {
  test.skip(process.platform !== "darwin", "Widths are those of the Mac font");
  const keys = [...codes.matchAll(/title: "errors\.(\w+)"/g)].map((m) => m[1]);
  expect(keys.length).toBeGreaterThan(20);
  const titles = fs.readdirSync(locales).flatMap((language) => {
    const { errors } = JSON.parse(
      fs.readFileSync(path.join(locales, language, "translation.json"), "utf8"),
    );
    return [...keys, "cleanupSkippedPercent"].map((key) => ({
      language,
      key,
      text: (errors[key] as string).replace("{{percent}}", "99"),
    }));
  });
  const cut = await page.evaluate(
    ([titles, room]) => {
      const probe = document.createElement("span");
      probe.style.cssText =
        "font: 500 12px -apple-system; white-space: nowrap; position: absolute";
      document.body.append(probe);
      return titles.filter(({ language, text }) => {
        probe.lang = language;
        probe.textContent = text;
        return probe.getBoundingClientRect().width > room;
      });
    },
    [titles, ROOM] as const,
  );
  expect(cut).toEqual([]);
});
