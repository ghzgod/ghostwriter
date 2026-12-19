import { test, expect, type Page } from "./test";
import { installTauriMock } from "./tauriMock";

/**
 * Every icon in settings draws at one size: 16px, on the 24-unit grid the
 * app's icon set uses. A glyph drawn on another grid (a 20-unit custom icon
 * at 16px looks a size smaller) or at 14px reads as a mistake next to its
 * neighbors, so the check walks every page and tab and measures each
 * icon-only button and every icon from the icon set, sidebar included.
 * Badges (a circle holding a smaller glyph, a flag stand-in) are their own
 * size. scripts/check-icon-sizes.ts holds the source to the same rule, for
 * screens this walk doesn't open.
 */

const ICON_PX = 16;
const GRID = 24;

const SETTINGS = {
  post_process_enabled: true,
  debug_mode: true,
  custom_words: ["Kubernetes"],
};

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

/** Icon-only buttons and icon-set glyphs on screen, with their size and grid. */
const icons = (page: Page) =>
  page.evaluate(() => {
    const out: { name: string; w: number; h: number; grid: string }[] = [];
    const seen = new Set<SVGSVGElement>();
    const add = (svg: SVGSVGElement, name: string) => {
      if (seen.has(svg) || svg.closest("[data-badge]")) return;
      seen.add(svg);
      const r = svg.getBoundingClientRect();
      if (r.width === 0 || r.height === 0) return;
      out.push({
        name,
        w: Math.round(r.width * 10) / 10,
        h: Math.round(r.height * 10) / 10,
        grid: svg.getAttribute("viewBox") ?? "(none)",
      });
    };
    for (const b of document.body.querySelectorAll("button")) {
      if ((b.textContent ?? "").trim() !== "") continue;
      const svgs = b.querySelectorAll<SVGSVGElement>(":scope svg");
      if (svgs.length !== 1) continue;
      add(
        svgs[0],
        b.getAttribute("aria-label") ?? b.getAttribute("title") ?? "(unnamed)",
      );
    }
    for (const svg of document.body.querySelectorAll<SVGSVGElement>(
      "svg.lucide",
    )) {
      const kind = [...svg.classList].find((c) => c.startsWith("lucide-"));
      const host = svg.closest("button, a, [role]");
      const label =
        host?.getAttribute("aria-label") ??
        host?.textContent?.trim().slice(0, 30) ??
        "";
      add(svg, `${kind ?? "icon"}${label ? ` in "${label}"` : ""}`);
    }
    return out;
  });

test("icons are one size on every settings page", async ({ page }) => {
  test.setTimeout(180_000);
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, { settings: SETTINGS });
  await page.goto("/");
  await page.locator("p[title]").first().waitFor();

  const problems = new Set<string>();
  let checked = 0;
  const scan = async (where: string) => {
    await page.waitForTimeout(150);
    for (const icon of await icons(page)) {
      checked++;
      if (icon.w !== ICON_PX || icon.h !== ICON_PX)
        problems.add(
          `${where} / ${icon.name}: ${icon.w}x${icon.h}px, should be ${ICON_PX}px`,
        );
      if (icon.grid !== `0 0 ${GRID} ${GRID}`)
        problems.add(
          `${where} / ${icon.name}: drawn on viewBox "${icon.grid}", should be "0 0 ${GRID} ${GRID}"`,
        );
    }
  };
  for (const label of await sectionLabels(page)) {
    await page.locator(`p[title="${label}"]`).first().click();
    await scan(label);
    for (const tab of (await tabNames(page)).slice(1)) {
      await page.getByRole("tab", { name: tab, exact: true }).click();
      await scan(`${label} / ${tab}`);
    }
  }
  // Dialogs: the Patterns editor, with a word chip and a try-it result.
  await page.locator('p[title="Dictionary"]').first().click();
  await page.getByRole("tab", { name: "Patterns", exact: true }).click();
  await page.getByRole("button", { name: "Edit Email Address" }).click();
  const words = page
    .getByRole("dialog")
    .getByRole("textbox", { name: "Only When I Mention" });
  await words.fill("email");
  await words.press("Enter");
  await scan("Dictionary / Patterns / edit dialog");
  await page.keyboard.press("Escape");

  expect(checked).toBeGreaterThan(5);
  expect([...problems], [...problems].join("\n")).toEqual([]);
});
