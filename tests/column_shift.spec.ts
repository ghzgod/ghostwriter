import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauriMock";

/**
 * Switching settings pages or tabs must never slide the page sideways. The
 * usual cause is a short page losing its scrollbar, so the check runs with
 * scrollbars drawn: headless Chromium hides them by default, which hides the
 * bug too, while the app's own WebView shows them with a mouse attached.
 */
test.use({ launchOptions: { ignoreDefaultArgs: ["--hide-scrollbars"] } });

const SETTINGS = { post_process_enabled: true, debug_mode: true };

const sectionLabels = (page: Page) =>
  page
    .locator("p[title]")
    .evaluateAll((els) =>
      els.map((e) => e.getAttribute("title") ?? "").filter(Boolean),
    );

const tabNames = (page: Page) =>
  page
    .locator('[role="tablist"] [role="tab"]')
    .evaluateAll((els) => els.map((e) => e.textContent?.trim() ?? ""));

const openTab = async (page: Page, name: string) => {
  await page.getByRole("tab", { name, exact: true }).click();
  await page.evaluate(() => document.fonts.ready);
};

/**
 * Where the page column sits: the left and right edges of every
 * `.settings-page` (the title band and the content). A short page loses its
 * scrollbar, which must not slide the column sideways.
 */
const columnEdges = (page: Page) =>
  page.locator(".settings-page").evaluateAll((els) =>
    els
      .map((e) => e.getBoundingClientRect())
      .filter((r) => r.width > 0)
      .map((r) => `${Math.round(r.left)}-${Math.round(r.right)}`)
      .join(" "),
  );

/** Whether the settings scroller needs a scrollbar on this page. */
const pageScrolls = (page: Page) =>
  page.locator(".settings-page").evaluateAll((els) =>
    els.some((el) => {
      let p = el.parentElement;
      while (p && getComputedStyle(p).overflowY !== "auto") p = p.parentElement;
      return !!p && p.scrollHeight > p.clientHeight;
    }),
  );

const GRANTED_MAC = {
  "plugin:macos-permissions|check_accessibility_permission": true,
  "plugin:macos-permissions|check_microphone_permission": true,
};

test.describe("page column stays put", () => {
  for (const platform of ["macos", "windows", "linux"]) {
    test(`across every section and tab, ${platform}`, async ({ page }) => {
      test.setTimeout(240_000);
      await installTauriMock(page, {
        settings: SETTINGS,
        platform,
        commands: platform === "macos" ? GRANTED_MAC : {},
      });
      const moved: string[] = [];
      let sawBoth = false;
      // A short window scrolls almost every page; a tall one leaves the short
      // pages (such as Dictionary, Punctuation) without a scrollbar.
      for (const height of [640, 1100]) {
        await page.setViewportSize({ width: 840, height });
        await page.goto("/");
        await page.locator("p[title]").first().waitFor();
        const seen = new Map<string, string>();
        const scrolls = new Set<boolean>();
        const record = async (where: string) => {
          await page.waitForTimeout(150);
          seen.set(where, await columnEdges(page));
          scrolls.add(await pageScrolls(page));
        };
        for (const label of await sectionLabels(page)) {
          await page.locator(`p[title="${label}"]`).first().click();
          await record(label);
          for (const tab of (await tabNames(page)).slice(1)) {
            await openTab(page, tab);
            await record(`${label} / ${tab}`);
          }
        }
        expect(seen.size).toBeGreaterThan(5);
        if (scrolls.size === 2) sawBoth = true;
        const first = [...seen.values()][0];
        for (const [where, edges] of seen)
          if (edges !== first)
            moved.push(
              `${height}px tall, ${where}: ${edges} (first page: ${first})`,
            );
      }
      // Otherwise the check proved nothing: no page lost its scrollbar.
      expect(sawBoth).toBe(true);
      expect(moved, moved.join("\n")).toEqual([]);
    });
  }
});
