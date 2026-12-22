import { test, expect, type Page } from "./test";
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
