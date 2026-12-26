import { readdirSync } from "node:fs";
import { test, expect, type Page } from "./test";
import { installTauriMock } from "./tauriMock";

// Labels that sit in fixed widths fit there in every language, at the
// smallest window: the sidebar, drop-down values, score heads and page tabs.

const LOCALES = readdirSync("src/i18n/locales");

// Linux test machines have no system face like the app's; theirs run wider.
const SLACK = process.platform === "linux" ? 1.15 : 1;

/** Visible texts wider than the box they are in, or wrapped inside a button. */
const misfits = (page: Page) =>
  page.evaluate((slack) => {
    const bad: string[] = [];
    const over = (el: Element, what: string) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      const text = range.getBoundingClientRect().width;
      const box = el.getBoundingClientRect().width;
      if (box > 0 && text > box * slack + 0.5)
        bad.push(`${what}: "${el.textContent}" ${text.toFixed(1)} in ${box}`);
    };
    document
      .querySelectorAll("nav p.truncate, aside p.truncate, p.truncate.text-sm")
      .forEach((el) => over(el, "sidebar"));
    document
      .querySelectorAll("[data-score-head]")
      .forEach((el) => over(el, "score head"));
    document
      .querySelectorAll("button[aria-haspopup] span.truncate")
      .forEach((el) => over(el, "drop-down"));
    document.querySelectorAll("[role=tab]").forEach((el) => {
      over(el, "tab");
      const range = document.createRange();
      range.selectNodeContents(el);
      const lines = new Set(
        [...range.getClientRects()].map((r) => Math.round(r.top / 8)),
      );
      if (slack === 1 && lines.size > 1)
        bad.push(`tab wraps: "${el.textContent}"`);
    });
    return bad;
  }, SLACK);

for (const language of LOCALES) {
  for (const platform of ["macos", "linux"])
    test(`fixed-width labels fit in ${language}, ${platform}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width: 840, height: 640 });
      await installTauriMock(page, {
        platform,
        settings: { app_language: language },
        commands: {
          "plugin:macos-permissions|check_accessibility_permission": true,
          "plugin:macos-permissions|check_microphone_permission": true,
        },
      });
      await page.goto("/");
      const seen: string[] = [];
      const items = page.locator("p.truncate.text-sm");
      await expect(items.first()).toBeVisible();
      for (let i = 0; i < (await items.count()); i++) {
        await items.nth(i).click();
        seen.push(...(await misfits(page)));
      }
      expect([...new Set(seen)]).toEqual([]);
    });
}
