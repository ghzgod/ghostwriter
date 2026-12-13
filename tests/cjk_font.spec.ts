import { test, expect } from "./test";
import { installTauriMock } from "./tauriMock";
import { takeLayoutShifts, watchLayoutShifts } from "./layoutShift";

/**
 * Windows and Linux draw Ghostwriter's own CJK strings (language names, the
 * Chinese script choice) in a bundled font. However late that font arrives,
 * the window waits for it, so the text never reflows and pushes what's
 * beside it.
 */
test("a late CJK font doesn't move the Chinese script choice", async ({
  page,
}) => {
  await page.route("**/cjk-subset*.woff2", async (route) => {
    await new Promise((done) => setTimeout(done, 800));
    await route.continue();
  });
  await installTauriMock(page, {
    platform: "linux",
    settings: { onboarding_completed: false },
  });
  await watchLayoutShifts(page);
  await page.addInitScript(() =>
    localStorage.setItem(
      "ghostwriter.onboarding",
      JSON.stringify({ step: "welcome", languages: ["zh"], script: "zh-Hans" }),
    ),
  );
  await page.goto("/");
  const radios = page
    .getByRole("radiogroup", { name: "Chinese characters" })
    .getByRole("radio");
  await expect(radios).toHaveCount(3);
  // The font is in before the first CJK text is drawn, so nothing reflows
  // when it lands (a fallback font's widths differ from machine to machine).
  expect(
    await page.evaluate(() =>
      document.fonts.check('600 13px "Ghostwriter CJK Subset"', "简体"),
    ),
  ).toBe(true);
  expect(await takeLayoutShifts(page)).toEqual([]);
});
