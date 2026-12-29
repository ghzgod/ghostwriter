import { test, expect, type Page } from "./test";
import { takeLayoutShifts } from "./layoutShift";
import { collectErrors, installTauriMock } from "./tauriMock";

const brand = (page: Page) =>
  page.getByRole("button", { name: "Ghostwriter Home" });

const mock = (page: Page) =>
  installTauriMock(page, {
    commands: {
      // 12,480 words is 312 min of typing; 105 min of speech leaves 3 h 27 min.
      get_usage_totals: { words: 12480, speech_ms: 105 * 60_000 },
      "plugin:app|version": "2.0.0-beta.1",
    },
  });

test.describe("splash page", () => {
  test("the brand opens it, shows the active state and the facts", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await mock(page);
    await page.goto("/");

    await expect(page.getByTestId("splash")).toHaveCount(0);
    await expect(brand(page)).not.toHaveAttribute("aria-current", "page");
    await brand(page).click();

    await expect(page.getByTestId("splash")).toBeVisible();
    await expect(brand(page)).toHaveAttribute("aria-current", "page");
    await expect(brand(page)).toHaveClass(/bg-accent-fill/);
    await expect(brand(page)).toHaveClass(/text-on-accent/);
    await expect(
      page.getByRole("heading", { name: "Ghostwriter" }),
    ).toHaveCount(1);

    const facts = page.locator(".splash-fact");
    await expect(facts.nth(0)).toContainText("Words Written");
    await expect(facts.nth(0)).toContainText("12,480");
    await expect(facts.nth(1)).toContainText("Typing Time Saved");
    await expect(facts.nth(1)).toContainText("3 h 27 min");
    await expect(facts.nth(2)).toContainText("Version");
    await expect(facts.nth(2)).toContainText("2.0 beta 1");
    expect(errors).toEqual([]);
  });

  test("the name and version read left to right in Arabic and Hebrew", async ({
    page,
  }) => {
    for (const language of ["ar", "he"]) {
      await installTauriMock(page, {
        settings: { app_language: language },
        commands: { "plugin:app|version": "2.0.0-beta.1" },
      });
      await page.goto("/");
      await page.locator("nav.sidebar > button").first().click();
      await expect(page.locator(".splash-fact").nth(2)).toContainText("beta");

      const lefts = await page
        .locator(".splash-word > span")
        .evaluateAll((els) => els.map((e) => e.getBoundingClientRect().left));
      expect(lefts).toEqual([...lefts].sort((a, b) => a - b));

      const [first, last] = await page
        .locator(".splash-fact bdi", { hasText: "2.0 beta 1" })
        .evaluate((el) => {
          const text = el.firstChild!;
          return [0, text.textContent!.length - 1].map((index) => {
            const range = document.createRange();
            range.setStart(text, index);
            range.setEnd(text, index + 1);
            return range.getBoundingClientRect().left;
          });
        });
      expect(last).toBeGreaterThan(first);
    }
  });

  test("Home is not listed among the regular rows", async ({ page }) => {
    await mock(page);
    await page.goto("/");
    await expect(page.locator('p[title="Home"]')).toHaveCount(0);
    // The brand, then History, Transcribe Files, General, Recording, Models,
    // Dictionary, Proofreading, Typing, Appearance, Beta, About.
    await expect(page.locator("nav.sidebar > button")).toHaveCount(12);
  });

  test("other sections still open, and leaving drops the active state", async ({
    page,
  }) => {
    await mock(page);
    await page.goto("/");
    await brand(page).click();
    await expect(page.getByTestId("splash")).toBeVisible();

    await page.locator('p[title="History"]').click();
    await expect(
      page.getByRole("heading", { name: "History", exact: true }),
    ).toBeVisible();
    await expect(page.getByTestId("splash")).toHaveCount(0);
    await expect(brand(page)).not.toHaveAttribute("aria-current", "page");

    await brand(page).click();
    await expect(page.getByTestId("splash")).toBeVisible();
  });

  test("the download count shows between Typing Time Saved and Version", async ({
    page,
  }) => {
    await installTauriMock(page, {
      latencyMs: 60,
      commands: {
        get_usage_totals: { words: 12480, speech_ms: 105 * 60_000 },
        get_download_count: 1234,
        "plugin:app|version": "2.0.0-beta.1",
      },
    });
    await page.goto("/");
    await brand(page).click();
    const facts = page.locator(".splash-fact");
    await expect(facts).toHaveCount(4);
    await expect(facts.nth(2)).toContainText("Downloads");
    await expect(facts.nth(2)).toContainText("1,234");
    await expect(facts.nth(3)).toContainText("Version");
  });

  test("the update date shows last, with its year", async ({ page }) => {
    await installTauriMock(page, {
      commands: {
        get_usage_totals: { words: 1248000, speech_ms: 9000 * 60_000 },
        get_download_count: 1234,
        // Noon UTC, so the day is the same in every nearby time zone.
        get_last_updated: Date.UTC(2026, 2, 14, 12) / 1000,
        "plugin:app|version": "2.0.0-beta.27",
      },
    });
    // The smallest the window goes.
    await page.setViewportSize({ width: 840, height: 640 });
    await page.goto("/");
    await brand(page).click();
    const facts = page.locator(".splash-fact");
    await expect(facts).toHaveCount(5);
    await expect(facts.nth(3)).toContainText("Version");
    await expect(facts.nth(4)).toContainText("Updated");
    await expect(facts.nth(4)).toContainText("Mar 14, 2026");
    // One line each, inside the page.
    const heights = await page
      .locator(".splash-fact strong")
      .evaluateAll((all) => all.map((el) => el.getBoundingClientRect().height));
    expect(new Set(heights).size).toBe(1);
    const nav = (await page.locator("nav.sidebar").boundingBox())!;
    const first = (await facts.first().boundingBox())!;
    const last = (await facts.last().boundingBox())!;
    expect(first.y).toBe(last.y);
    expect(first.x).toBeGreaterThan(nav.x + nav.width + 14);
    expect(last.x + last.width).toBeLessThan(840 - 14);
  });

  test("the facts fit one line in every language and never move the name", async ({
    page,
  }) => {
    test.setTimeout(90_000);
    const facts = {
      get_usage_totals: { words: 1248000, speech_ms: 9000 * 60_000 },
      get_download_count: 1234,
      "plugin:app|version": "2.0.0-beta.27",
    };
    await installTauriMock(page, {
      latencyMs: 400,
      commands: { ...facts, get_last_updated: Math.floor(Date.now() / 1000) },
    });
    await page.setViewportSize({ width: 880, height: 680 });
    await page.goto("/");
    await brand(page).click();
    const row = page.locator(".splash-facts");
    const name = page.locator(".splash-word");
    await expect(row).toHaveAttribute("data-loading", "true");
    const before = (await name.boundingBox())!.y;
    await expect(row).toHaveAttribute("data-loading", "false");
    expect((await name.boundingBox())!.y).toBeCloseTo(before, 0);

    // Every language, with its widest month in the date.
    const wrapped = await page.evaluate(async () => {
      const url = "/src/i18n/index.ts";
      const { default: i18n, SUPPORTED_LANGUAGES } = await import(
        /* @vite-ignore */ url
      );
      const bad: string[] = [];
      for (const { code: lang } of SUPPORTED_LANGUAGES) {
        await i18n.changeLanguage(lang);
        await new Promise((done) => setTimeout(done, 700));
        const all = [...document.querySelectorAll(".splash-fact")];
        const date = all[4].querySelector("strong")!;
        for (let month = 0; month < 12; month++) {
          date.textContent = new Intl.DateTimeFormat(lang, {
            month: "short",
            day: "numeric",
            year: "numeric",
          }).format(new Date(2026, month, 28));
          const tops = all.map((el) => el.getBoundingClientRect().top);
          if (new Set(tops).size > 1) bad.push(`${lang} month ${month + 1}`);
        }
      }
      return bad;
    });
    // Linux test machines have no system face like the app's; theirs run wider,
    // so there only the two-line fallback below is checked.
    if (process.platform !== "linux") expect(wrapped).toEqual([]);

    // At the smallest window some take two lines; the name stays where a
    // single line puts it, and the second line stays on the page.
    await page.setViewportSize({ width: 840, height: 640 });
    const moved = await page.evaluate(async () => {
      const url = "/src/i18n/index.ts";
      const { default: i18n } = await import(/* @vite-ignore */ url);
      const top = () =>
        document.querySelector(".splash-word")!.getBoundingClientRect().top;
      await i18n.changeLanguage("en");
      await new Promise((done) => setTimeout(done, 700));
      const start = top();
      const bad: string[] = [];
      let twoLines = 0;
      for (const lang of ["ca", "hy", "pt", "ru"]) {
        await i18n.changeLanguage(lang);
        await new Promise((done) => setTimeout(done, 700));
        const boxes = [...document.querySelectorAll(".splash-fact")].map((el) =>
          el.getBoundingClientRect(),
        );
        if (new Set(boxes.map((b) => b.top)).size > 1) twoLines++;
        if (Math.abs(top() - start) > 0.5) bad.push(`${lang} moved`);
        if (boxes.some((b) => b.bottom > window.innerHeight))
          bad.push(`${lang} cut off`);
      }
      return { bad, twoLines };
    });
    expect(moved.bad).toEqual([]);
    expect(moved.twoLines).toBeGreaterThan(0);
    // Switching languages moves the page on purpose; the guard needn't see it.
    await takeLayoutShifts(page);
  });

  test("with no download count the row is left out", async ({ page }) => {
    await mock(page);
    await page.goto("/");
    await brand(page).click();
    const facts = page.locator(".splash-fact");
    await expect(facts.nth(2)).toContainText("Version");
    await expect(facts).toHaveCount(3);
    await expect(page.getByText("Downloads")).toHaveCount(0);
  });

  test("the facts show all at once, so the row never slides sideways", async ({
    page,
  }) => {
    await installTauriMock(page, {
      latencyMs: 600,
      commands: {
        get_download_count: 1234,
        "plugin:app|version": "2.0.0-beta.1",
      },
    });
    await page.goto("/");
    await brand(page).click();
    const facts = page.locator(".splash-facts");
    await expect(facts).toHaveAttribute("data-loading", "true");
    await expect(facts).toHaveCSS("visibility", "hidden");
    await expect(facts).toHaveAttribute("data-loading", "false", {
      timeout: 20_000,
    });
    await expect(facts).toHaveCSS("visibility", "visible");
    await expect(page.locator(".splash-fact")).toHaveCount(4);
  });

  test("the facts keep their height while loading", async ({ page }) => {
    await mock(page);
    await page.goto("/");
    await brand(page).click();
    const box = await page.locator(".splash-facts").boundingBox();
    await expect(page.locator(".splash-fact strong").first()).toHaveAttribute(
      "data-loading",
      "false",
    );
    const after = await page.locator(".splash-facts").boundingBox();
    expect(after?.height).toBe(box?.height);
  });

  test("reduced motion shows the final state with no animation", async ({
    page,
  }) => {
    await page.emulateMedia({ reducedMotion: "reduce" });
    await mock(page);
    await page.goto("/");
    await brand(page).click();
    await expect(page.getByTestId("splash")).toBeVisible();

    const letters = page.locator(".splash-word span:not(.splash-caret)");
    await expect(letters).toHaveCount(11);
    for (let i = 0; i < 11; i++) {
      expect(
        await letters.nth(i).evaluate((el) => getComputedStyle(el).opacity),
      ).toBe("1");
    }
    const names = await page
      .locator(".splash *")
      .evaluateAll((els) =>
        els.map((el) => getComputedStyle(el).animationName),
      );
    expect(names.every((n) => n === "none")).toBe(true);
    const caret = page.locator(".splash-caret");
    expect(await caret.evaluate((el) => getComputedStyle(el).opacity)).toBe(
      "1",
    );
  });
});
