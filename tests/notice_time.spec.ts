import { test, expect, type Page } from "./test";
import { installTauriMock } from "./tauriMock";

// Each notice says when it happened: a full date and time under its text.

test.use({ timezoneId: "UTC" });

const open = async (page: Page, language: string) => {
  await page.setViewportSize({ width: 840, height: 640 });
  await installTauriMock(page, {
    settings: { app_language: language },
    commands: {
      get_active_notices: [
        {
          code: "PostProcessFailed",
          level: "warning",
          source: "dictation",
          detail: null,
          // Mar 4, 2026, 14:32 UTC
          at: 1772634720,
        },
        {
          code: "FileTranscriptionFailed",
          level: "error",
          source: "file",
          detail: "The file has no sound",
          // Dec 31, 2025, 09:05 UTC
          at: 1767171900,
        },
      ],
      "plugin:macos-permissions|check_accessibility_permission": true,
      "plugin:macos-permissions|check_microphone_permission": true,
    },
  });
  await page.goto("/");
  await page.locator("[data-window-footer] [data-notices]").first().click();
};

const times = (page: Page) => page.locator("[data-notices] time");

test("every notice shows the date and time it happened", async ({ page }) => {
  await open(page, "en");
  await expect(times(page)).toHaveText([
    /^Mar 4, 2026, 2:32\sPM$/,
    /^Dec 31, 2025, 9:05\sAM$/,
  ]);
  await expect(times(page).first()).toHaveAttribute(
    "datetime",
    "2026-03-04T14:32:00.000Z",
  );
});

test("the time is on one line, below the text and level with it", async ({
  page,
}) => {
  for (const language of ["en", "de", "ru", "ja", "ar"]) {
    await open(page, language);
    const rows = await times(page).evaluateAll((all) =>
      all.map((el) => {
        const box = el.getBoundingClientRect();
        const lineHeight = parseFloat(getComputedStyle(el).lineHeight);
        const above = el.previousElementSibling!.getBoundingClientRect();
        return {
          lines: Math.round(box.height / lineHeight),
          gap: box.top - above.bottom,
          start: Math.abs(box.left - above.left),
          clipped: el.scrollWidth > el.clientWidth,
        };
      }),
    );
    expect(rows, language).toHaveLength(2);
    for (const row of rows) {
      expect(row, language).toMatchObject({ lines: 1, clipped: false });
      expect(row.gap, language).toBeGreaterThanOrEqual(2);
      expect(row.start, language).toBeLessThanOrEqual(0.5);
    }
  }
});
