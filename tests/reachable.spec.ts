import { test, expect, type Page } from "@playwright/test";
import { installModelApp } from "./modelFixtures";

/**
 * Every control on every page has to take a click where it is drawn, and every
 * page title starts at the same x. Runs on each platform, because macOS moves
 * the page titles into the window's toolbar band, where they ignore the
 * pointer so the window drags through them: anything put inside a title there
 * looks fine and cannot be clicked. Sub-pages (All Models) are visited too.
 */

const PLATFORMS = ["macos", "windows", "linux"] as const;

/**
 * Runs in the page: controls whose drawn area gives the click to something
 * else. With `onlyNew`, just the controls that appeared since `markSeen` (an
 * open menu, wherever it draws), checked where they are without scrolling.
 */
function unreachable(onlyNew: boolean): string[] {
  const root = document.body;
  const selector = [
    "button",
    "a[href]",
    "input:not([type=hidden])",
    "select",
    "textarea",
    '[role="button"]',
    '[role="switch"]',
    '[role="checkbox"]',
    '[role="tab"]',
    '[role="option"]',
    '[role="menuitem"]',
  ].join(",");
  const name = (el: Element) =>
    (
      el.getAttribute("aria-label") ||
      el.getAttribute("title") ||
      el.textContent ||
      el.tagName
    )
      .trim()
      .replace(/\s+/g, " ")
      .slice(0, 50);
  const takes = (el: Element, hit: Element | null) =>
    !!hit &&
    (hit === el ||
      el.contains(hit) ||
      (hit instanceof HTMLLabelElement && hit.control === el) ||
      (el instanceof HTMLInputElement &&
        [...(el.labels ?? [])].some((l) => l.contains(hit))));
  const out: string[] = [];
  for (const el of root.querySelectorAll(selector)) {
    if (onlyNew && el.hasAttribute("data-scan-seen")) continue;
    if ((el as HTMLButtonElement).disabled) continue;
    if (el.closest('[inert], [aria-disabled="true"]')) continue;
    const s = getComputedStyle(el);
    if (s.visibility === "hidden" || s.display === "none") continue;
    let r = el.getBoundingClientRect();
    // Visually hidden inputs (a switch's real checkbox) are clicked through
    // their label, which the label check covers.
    if (r.width < 4 || r.height < 4) continue;
    if (Number(s.opacity) === 0 && !(el instanceof HTMLInputElement)) continue;
    // A menu's own list scrolls; "nearest" moves only that list, so the
    // menu stays open and anchored.
    el.scrollIntoView(
      onlyNew
        ? { block: "nearest", inline: "nearest" }
        : { block: "center", inline: "nearest" },
    );
    r = el.getBoundingClientRect();
    if (
      r.top < 0 ||
      r.bottom > innerHeight ||
      r.left < 0 ||
      r.right > innerWidth
    ) {
      out.push(`"${name(el)}" can't be scrolled inside the window`);
      continue;
    }
    const y = r.top + r.height / 2;
    const points = [0.5, 0.25, 0.75].map((f) => r.left + r.width * f);
    const missed = points.filter(
      (x) => !takes(el, document.elementFromPoint(x, y)),
    );
    // A menu item is a plain name: no trailing "…" that the same action
    // spelled elsewhere (a toolbar button) doesn't have.
    if (onlyNew && /(…|\.\.\.)$/.test((el.textContent ?? "").trim())) {
      out.push(`"${name(el)}" ends in an ellipsis`);
    }
    if (missed.length) {
      const hit = document.elementFromPoint(r.left + r.width / 2, y);
      out.push(
        `"${name(el)}" at (${Math.round(r.left)}, ${Math.round(r.top)}) ${Math.round(r.width)}x${Math.round(r.height)}: ` +
          `pointer-events=${s.pointerEvents}, click lands on <${hit?.tagName.toLowerCase()} class="${(hit?.getAttribute("class") ?? "").slice(0, 60)}">`,
      );
    }
  }
  return out;
}

/** Runs in the page: the left edge of the visible page title's text. */
function titleStart(): number | null {
  for (const h of document.querySelectorAll("h1")) {
    const r = h.getBoundingClientRect();
    if (r.width < 4 || r.height < 4) continue;
    // The first letter, not the box: an icon or button inside the title
    // would otherwise hide a shifted title.
    const walker = document.createTreeWalker(h, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      if (!n.textContent?.trim()) continue;
      const range = document.createRange();
      range.selectNodeContents(n);
      return Math.round(range.getBoundingClientRect().left * 2) / 2;
    }
  }
  return null;
}

const open = async (page: Page, platform: string) => {
  // Words, a folder and the unsure card on, so the Dictionary's row menus
  // and card rows are drawn too.
  await installModelApp(page, {
    platform,
    settings: {
      custom_words: ["Kubernetes", "Zed"],
      dictionary_folders: [{ name: "Tech", words: ["Zed"], collapsed: false }],
      ask_when_unsure: true,
    },
  });
  await page.setViewportSize({ width: 840, height: 640 });
  await page.goto("/");
  await page.locator("nav p[title]").first().waitFor();
};

const sections = (page: Page) =>
  page
    .locator("nav p[title]")
    .evaluateAll((ps) => ps.map((p) => p.getAttribute("title") ?? ""));

const visit = async (page: Page, label: string) => {
  await page.locator(`nav p[title="${label}"]`).first().click();
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(150);
};

/** The names of the page's tabs, if it has a tablist. */
const tabNames = (page: Page) =>
  page
    .locator('[role="tablist"] [role="tab"]')
    .evaluateAll((els) => els.map((e) => e.textContent?.trim() ?? ""));

/** Opens a tab by name and lets it settle. */
const openTab = async (page: Page, name: string) => {
  await page.getByRole("tab", { name, exact: true }).click();
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(200);
};

const openAllModels = async (page: Page) => {
  await visit(page, "Models");
  await page.getByRole("button", { name: /^All \d+ Models?/ }).click();
  await expect(page.getByRole("heading", { name: "All Models" })).toBeVisible();
};

/** Opens each pop-up menu on the page and checks what it shows. */
const menuProblems = async (page: Page, where: string) => {
  const out: string[] = [];
  // Number the triggers once, so a menu that stays open can't shift the rest.
  const n = await page
    .locator('button[aria-haspopup]:not([aria-expanded="true"])')
    .evaluateAll((els) => {
      els.forEach((el, i) => el.setAttribute("data-scan-trigger", String(i)));
      return els.length;
    });
  for (let i = 0; i < n; i++) {
    const trigger = page.locator(`[data-scan-trigger="${i}"]`);
    if (!(await trigger.isVisible()) || !(await trigger.isEnabled())) continue;
    await trigger.scrollIntoViewIfNeeded();
    await page.evaluate(() =>
      document.body
        .querySelectorAll("*")
        .forEach((el) => el.setAttribute("data-scan-seen", "")),
    );
    await trigger.click();
    await page.waitForTimeout(120);
    const found = await page.evaluate(unreachable, true);
    const label = (
      (await trigger.getAttribute("aria-label")) ??
      (await trigger.textContent()) ??
      ""
    )
      .trim()
      .slice(0, 30);
    out.push(...found.map((f) => `${where}, menu "${label}": ${f}`));
    await page.keyboard.press("Escape");
    await page.waitForTimeout(60);
    if ((await trigger.getAttribute("aria-expanded")) === "true") {
      await trigger.click();
      await page.waitForTimeout(60);
    }
  }
  await page.evaluate(() =>
    document
      .querySelectorAll("[data-scan-seen], [data-scan-trigger]")
      .forEach((el) => {
        el.removeAttribute("data-scan-seen");
        el.removeAttribute("data-scan-trigger");
      }),
  );
  return out;
};

for (const platform of PLATFORMS) {
  test.describe(`${platform}`, () => {
    test("every control takes a click where it is drawn", async ({ page }) => {
      test.setTimeout(240_000);
      await open(page, platform);
      const problems: string[] = [];
      const labels = await sections(page);
      expect(labels.length).toBeGreaterThan(5);
      for (const label of labels) {
        await visit(page, label);
        problems.push(
          ...(await page.evaluate(unreachable, false)).map(
            (f) => `${label}: ${f}`,
          ),
        );
        problems.push(...(await menuProblems(page, label)));
        // A tabbed page: every other tab is drawn and checked the same way.
        for (const tab of (await tabNames(page)).slice(1)) {
          await openTab(page, tab);
          const where = `${label} / ${tab}`;
          problems.push(
            ...(await page.evaluate(unreachable, false)).map(
              (f) => `${where}: ${f}`,
            ),
          );
          problems.push(...(await menuProblems(page, where)));
        }
      }
      await openAllModels(page);
      problems.push(
        ...(await page.evaluate(unreachable, false)).map(
          (f) => `All Models: ${f}`,
        ),
      );
      problems.push(...(await menuProblems(page, "All Models")));
      expect(problems, problems.join("\n")).toEqual([]);
    });

    test("every page title starts at the same x, sub-pages included", async ({
      page,
    }) => {
      await open(page, platform);
      const starts: Record<string, number | null> = {};
      for (const label of await sections(page)) {
        await visit(page, label);
        starts[label] = await page.evaluate(titleStart);
      }
      await openAllModels(page);
      starts["All Models"] = await page.evaluate(titleStart);
      const drawn = Object.entries(starts).filter(([, x]) => x !== null);
      expect(drawn.length).toBeGreaterThan(5);
      const first = drawn[0][1];
      const off = drawn.filter(
        ([, x]) => Math.abs((x ?? 0) - (first ?? 0)) > 0.5,
      );
      expect(off, JSON.stringify(starts)).toEqual([]);
    });

    test("All Models' back arrow returns to Models and sits clear of the title", async ({
      page,
    }) => {
      await open(page, platform);
      await openAllModels(page);
      const back = page.getByRole("button", { name: "Back", exact: true });
      const arrow = (await back.boundingBox())!;
      const title = (await page
        .getByRole("heading", { name: "All Models" })
        .boundingBox())!;
      // Wholly in the window, before the title, not over it.
      expect(arrow.x).toBeGreaterThanOrEqual(0);
      expect(arrow.x + arrow.width).toBeLessThanOrEqual(title.x + 0.5);
      // A real click: Playwright refuses one that something else would take.
      await back.click({ timeout: 3000 });
      await expect(
        page.getByRole("button", { name: /^All \d+ Models?/ }),
      ).toBeVisible();
    });
  });
}
