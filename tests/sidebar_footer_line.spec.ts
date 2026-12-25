import { test, expect, type Page } from "./test";
import { installTauriMock } from "./tauriMock";

/**
 * The sidebar's bottom band (the model picker) and the window's footer are
 * one height, so their separator lines meet across the window. Checked with
 * the footer showing a notice, at two window sizes and on every platform's
 * layout.
 */

const NOTICE = {
  code: "PasteFailed",
  level: "error",
  source: "dictation",
  detail: null,
  at: 1772634720,
};

const lines = (page: Page) =>
  page.evaluate(() => {
    const top = (sel: string) => {
      const el = document.querySelector(sel);
      return el ? Math.round(el.getBoundingClientRect().top * 10) / 10 : null;
    };
    return {
      sidebar: top("[data-sidebar-footer]"),
      footer: top("[data-window-footer]"),
    };
  });

for (const platform of ["macos", "windows", "linux"] as const) {
  for (const [width, height] of [
    [900, 640],
    [1280, 900],
  ]) {
    test(`${platform} ${width}x${height}: the sidebar's line meets the footer's`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height });
      await installTauriMock(page, {
        platform,
        commands: {
          get_active_notices: [NOTICE],
          "plugin:macos-permissions|check_accessibility_permission": true,
          "plugin:macos-permissions|check_microphone_permission": true,
        },
      });
      await page.goto("/");
      await expect(page.locator("[data-window-footer]")).toBeVisible();
      const at = await lines(page);
      expect(at.sidebar, JSON.stringify(at)).not.toBeNull();
      expect(at.sidebar, JSON.stringify(at)).toBe(at.footer);
    });
  }
}
