import { readFileSync } from "fs";
import { test, expect, type Page } from "./test";
import {
  IN_USE_ID,
  READY_ID,
  REMOTE_ID,
  UNRATED_ID,
  everySpeechModel,
  installModelApp,
} from "./modelFixtures";
import { tauriCalls } from "./tauriMock";

const sidebarItem = (page: Page, label: string) =>
  page.locator(`p[title="${label}"]`);

const row = (page: Page, id: string) => page.locator(`[data-row="${id}"]`);

const opacity = (loc: ReturnType<Page["locator"]>) =>
  loc.evaluate((el) => Number(getComputedStyle(el).opacity));

const openModels = async (page: Page) => {
  await page.setViewportSize({ width: 1100, height: 900 });
  await installModelApp(page);
  await page.goto("/");
  await sidebarItem(page, "Models").click();
  await expect(row(page, IN_USE_ID())).toBeVisible();
};

const openGhostEdit = async (page: Page) => {
  await page.setViewportSize({ width: 1100, height: 900 });
  await installModelApp(page);
  await page.goto("/");
  await sidebarItem(page, "Proofreading").click();
  await expect(row(page, "c-use")).toBeVisible();
};

test.describe("model rows on the Models page", () => {
  test("the model in use has a check, no text and no checkbox", async ({
    page,
  }) => {
    await openModels(page);
    const inUse = row(page, IN_USE_ID());
    const mark = inUse.locator("[data-mark]");
    const box = await mark.boundingBox();
    expect(box?.width).toBe(20);
    const check = mark.locator("svg");
    await expect(check).toHaveCount(1);
    const size = await check.boundingBox();
    expect(Math.round(size!.width)).toBe(16);
    // The check is the accent colour.
    const same = await check.evaluate((el) => {
      const probe = document.createElement("span");
      probe.className = "text-accent";
      document.body.appendChild(probe);
      const accent = getComputedStyle(probe).color;
      probe.remove();
      return getComputedStyle(el).color === accent;
    });
    expect(same).toBe(true);
    await expect(inUse).not.toContainText("In Use");
    await expect(page.getByText("In Use", { exact: false })).toHaveCount(0);
    await expect(page.getByRole("checkbox")).toHaveCount(0);
    // Other rows leave the mark column empty.
    await expect(row(page, READY_ID()).locator("[data-mark] svg")).toHaveCount(
      0,
    );
    // The in-use row has no push button.
    await expect(inUse.locator("[data-push]")).toHaveCount(0);
  });

  test("Use shows on hover and on keyboard focus, and switches the model", async ({
    page,
  }) => {
    await openModels(page);
    const ready = row(page, READY_ID());
    const use = ready.getByRole("button", { name: "Use", exact: true });
    await page.mouse.move(2, 2);
    expect(await opacity(use)).toBe(0);
    await ready.hover();
    await expect.poll(() => opacity(use)).toBe(1);
    await page.mouse.move(2, 2);
    await expect.poll(() => opacity(use)).toBe(0);
    await use.focus();
    await expect.poll(() => opacity(use)).toBe(1);
    await use.press("Enter");
    await expect
      .poll(async () =>
        (await tauriCalls(page)).some((c) => c.cmd === "set_active_model"),
      )
      .toBe(true);
  });

  test("each model says what it is good for and how it measured", async ({
    page,
  }) => {
    await openModels(page);
    const inUse = row(page, IN_USE_ID());
    await expect(inUse).toContainText("Best for English (US)");
    await expect(inUse.locator("[data-facts]")).toHaveText(
      /^\d+\.\d% errors · \d+(\.\d)? s \/ 30 s · 640 MB$/,
    );
    // A model of several languages counts them, and names its best ones.
    const several = row(page, READY_ID());
    await expect(several).toContainText("Good for English and Italian");
    await expect(several.locator("[data-facts]")).toContainText("languages");
    // Nothing is cut short in the narrowest window, in English.
    await page.setViewportSize({ width: 840, height: 640 });
    const cut = await page
      .locator("[data-place] span[title]")
      .evaluateAll((els) =>
        els
          .filter((el) => el.scrollWidth > el.clientWidth)
          .map((el) => el.textContent),
      );
    expect(cut).toEqual([]);
    // The room Linux's wider font needs, clear of the score beside it. A
    // scrollbar that takes up space narrows the row by its own width.
    const text = (await several.locator("[data-facts]").boundingBox())!;
    const scrollbar = await several.evaluate((el) => {
      let at = el.parentElement;
      while (at && !/auto|scroll/.test(getComputedStyle(at).overflowY))
        at = at.parentElement;
      return at ? at.offsetWidth - at.clientWidth : 0;
    });
    expect(text.width).toBeGreaterThanOrEqual(296 - scrollbar);
    const digits = await several
      .locator('[data-score="accuracy"]')
      .evaluate((el) => {
        const range = document.createRange();
        range.selectNodeContents(el);
        return range.getBoundingClientRect().left;
      });
    expect(digits - (text.x + text.width)).toBeGreaterThanOrEqual(4);
  });

  test("a language the curated models hear badly gets the best of all", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1100, height: 900 });
    await installModelApp(page, {
      commands: { get_available_models: everySpeechModel() },
      settings: { spoken_languages: ["ka"] },
    });
    await page.goto("/");
    await sidebarItem(page, "Models").click();
    const best = page.locator("[data-row]", { hasText: "Best for Georgian" });
    await expect(best).toHaveCount(1);
    await expect(best).toContainText("GigaAM Multilingual v2");
    await expect(best.locator("[data-facts]")).toContainText("6.5% errors");
  });

  test("words in the accuracy column keep clear of the row's text", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 840, height: 640 });
    await installModelApp(page, {
      commands: { get_available_models: everySpeechModel() },
      settings: { spoken_languages: ["ba"] },
    });
    await page.goto("/");
    await sidebarItem(page, "Models").click();
    const words = page.locator("[data-place]").filter({
      has: page.locator('[data-score="accuracy"]', { hasText: "Not Rated" }),
    });
    await expect(words.first()).toBeVisible();
    const gaps = await words.evaluateAll((rows) =>
      rows.map((el) => {
        const text = el.querySelector("[data-facts]")!.getBoundingClientRect();
        const cell = el.querySelector('[data-score="accuracy"]')!;
        return cell.getBoundingClientRect().left - text.right;
      }),
    );
    expect(Math.min(...gaps)).toBeGreaterThanOrEqual(0);
  });

  test("the best model for a language none hears well says so", async ({
    page,
  }) => {
    for (const app_language of ["en", "bg", "fr", "id", "pl", "ru", "uk"]) {
      await page.setViewportSize({ width: 840, height: 640 });
      await installModelApp(page, {
        commands: { get_available_models: everySpeechModel() },
        settings: { spoken_languages: ["am"], app_language },
      });
      await page.goto("/");
      const text = (
        JSON.parse(
          readFileSync(
            `src/i18n/locales/${app_language}/translation.json`,
            "utf8",
          ),
        ) as { modelTable: { descriptor: { weakBest: string } } }
      ).modelTable.descriptor.weakBest;
      await page.locator("p[title]").first().waitFor();
      for (const item of await page.locator("p[title]").all()) {
        if (await page.locator("[data-row]").count()) break;
        await item.click();
      }
      const line = page.locator("[data-row] span[title]", { hasText: text });
      await expect(line).toHaveCount(1);
      expect(
        await line.evaluate((el) => el.scrollWidth - el.clientWidth),
      ).toBeLessThanOrEqual(0);
    }
  });

  test("the ellipsis menu holds Use, Show in Finder and Delete", async ({
    page,
  }) => {
    await openModels(page);
    const ready = row(page, READY_ID());
    const more = ready.getByRole("button", { name: /More actions/ });
    const box = await more.boundingBox();
    expect(box?.width).toBe(24);
    expect(box?.height).toBe(24);
    await more.click();
    const items = page.getByRole("menu").getByRole("menuitem");
    await expect(items).toHaveText(["Use", "Show in Finder", "Delete"]);
    // Level with the button and at least as wide.
    const menu = await page.getByRole("menu").boundingBox();
    expect(Math.abs(menu!.y - box!.y)).toBeLessThanOrEqual(1);
    expect(menu!.width).toBeGreaterThanOrEqual(box!.width);
    await items.nth(2).click();
    // Delete keeps its confirmation.
    await expect(ready).toContainText("Delete");
    await expect(ready.getByRole("button", { name: "Cancel" })).toBeVisible();
    await ready.getByRole("button", { name: "Cancel" }).click();
    await expect(ready.getByRole("button", { name: "Cancel" })).toHaveCount(0);
  });

  test("the model in use cannot be picked from its own menu", async ({
    page,
  }) => {
    await openModels(page);
    await row(page, IN_USE_ID())
      .getByRole("button", { name: /More actions/ })
      .click();
    await expect(page.getByRole("menuitem").first()).toBeDisabled();
  });

  test("a model that is not downloaded gets a Download button at its label width", async ({
    page,
  }) => {
    await openModels(page);
    // The not-downloaded model sits under Recommended.
    const remote = row(page, REMOTE_ID());
    const download = remote.getByRole("button", { name: "Download" });
    await expect(download).toBeVisible();
    const w = (await download.boundingBox())!.width;
    expect(w).toBeLessThan(110);
    await expect(remote.locator("[data-mark] svg")).toHaveCount(0);
    await expect(
      remote.getByRole("button", { name: /More actions/ }),
    ).toHaveCount(0);
  });

  test("an unrated model says Not Rated once, never a question mark", async ({
    page,
  }) => {
    await openModels(page);
    const custom = row(page, UNRATED_ID);
    await expect(custom.getByText("Not Rated")).toHaveCount(1);
    const cell = custom.getByTestId("not-rated");
    const style = await cell.evaluate((el) => {
      const s = getComputedStyle(el);
      return { size: s.fontSize, line: s.lineHeight };
    });
    expect(style).toEqual({ size: "11px", line: "14px" });
    // It spans both score columns: 56 + 8 + 56.
    expect((await cell.boundingBox())!.width).toBe(120);
    await expect(page.getByText("?", { exact: true })).toHaveCount(0);
    // Rated rows keep their two numbers.
    await expect(row(page, IN_USE_ID())).not.toContainText("Not Rated");
  });
});

test.describe("model rows in Proofreading", () => {
  test("use the same row: check, Use on hover, menu, Not Rated", async ({
    page,
  }) => {
    await openGhostEdit(page);
    await expect(row(page, "c-use").locator("[data-mark] svg")).toHaveCount(1);
    await expect(row(page, "c-use")).not.toContainText("In Use");
    await expect(row(page, "c-ready").locator("[data-mark] svg")).toHaveCount(
      0,
    );
    const use = row(page, "c-ready").getByRole("button", {
      name: "Use",
      exact: true,
    });
    await page.mouse.move(2, 2);
    expect(await opacity(use)).toBe(0);
    await row(page, "c-ready").hover();
    await expect.poll(() => opacity(use)).toBe(1);
    await row(page, "c-ready")
      .getByRole("button", { name: /More actions/ })
      .click();
    await expect(page.getByRole("menuitem")).toHaveText([
      "Use",
      "Show in Finder",
      "Delete",
    ]);
    await page.keyboard.press("Escape");
    await expect(row(page, "c-custom").getByText("Not Rated")).toHaveCount(1);
    const dl = row(page, "c-remote").getByRole("button", { name: "Download" });
    expect((await dl.boundingBox())!.width).toBeLessThan(110);
  });

  test("Test is a button at its label width, not a stretched column", async ({
    page,
  }) => {
    await openGhostEdit(page);
    const test = page.getByRole("button", { name: "Test", exact: true });
    const w = (await test.boundingBox())!.width;
    expect(w).toBeLessThanOrEqual(80);
    expect((await test.boundingBox())!.height).toBe(24);
  });
});

test.describe("page details", () => {
  test("History lists dictations first, with Storage below", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1100, height: 900 });
    await installModelApp(page);
    await page.goto("/");
    await sidebarItem(page, "History").click();
    const empty = page.getByText("No dictations yet.");
    const storage = page.getByRole("heading", { name: "Storage" });
    await expect(empty).toBeVisible();
    await expect(storage).toBeVisible();
    const a = (await empty.boundingBox())!;
    const b = (await storage.boundingBox())!;
    expect(a.y).toBeLessThan(b.y);
  });

  test("About shows the version in 11/14 secondary text under the name", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1100, height: 900 });
    await installModelApp(page, {
      commands: { "plugin:app|version": "2.0.0-beta.1" },
    });
    await page.goto("/");
    await sidebarItem(page, "About").click();
    const version = page.getByTestId("app-version");
    await expect(version).toContainText("2.0.0-beta.1");
    const style = await version.evaluate((el) => {
      const s = getComputedStyle(el);
      return { size: s.fontSize, line: s.lineHeight };
    });
    expect(style).toEqual({ size: "11px", line: "14px" });
    const name = (await page
      .getByText("Ghostwriter", { exact: true })
      .last()
      .boundingBox())!;
    const v = (await version.boundingBox())!;
    expect(v.y - (name.y + name.height)).toBeLessThanOrEqual(6);
    expect(v.y).toBeGreaterThanOrEqual(name.y + name.height - 1);
  });

  test("General shows the current model name before the chevron", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1100, height: 900 });
    await installModelApp(page);
    await page.goto("/");
    const rowBtn = page.getByRole("button", { name: /Speech Model/ });
    await expect(rowBtn).toContainText("Parakeet Unified English 0.6B");
  });
});

test.describe("review fixes", () => {
  test("scores are centred under their headers on both pages", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1100, height: 900 });
    await installModelApp(page);
    await page.goto("/");
    for (const [label, rowId] of [
      ["Models", IN_USE_ID()],
      ["Proofreading", "c-use"],
    ] as const) {
      await sidebarItem(page, label).click();
      const r = row(page, rowId);
      await expect(r).toBeVisible();
      for (const kind of ["accuracy", "speed"]) {
        const head = (await page
          .locator(`[data-score-head="${kind}"]:visible`)
          .first()
          .boundingBox())!;
        const cell = (await r.locator(`[data-score="${kind}"]`).boundingBox())!;
        const text = (await r
          .locator(`[data-score="${kind}"] b`)
          .boundingBox())!;
        const hc = head.x + head.width / 2;
        expect(Math.abs(hc - (cell.x + cell.width / 2))).toBeLessThanOrEqual(2);
        expect(Math.abs(hc - (text.x + text.width / 2))).toBeLessThanOrEqual(2);
      }
    }
    // Always one decimal.
    await expect(
      row(page, "c-use").locator("[data-score] b").first(),
    ).toHaveText("8.0");
  });

  test("Not Rated is centred across both score columns", async ({ page }) => {
    await openModels(page);
    const cell = (await row(page, UNRATED_ID)
      .getByTestId("not-rated")
      .boundingBox())!;
    const text = (await row(page, UNRATED_ID)
      .getByText("Not Rated")
      .boundingBox())!;
    const a = (await page
      .locator('[data-score-head="accuracy"]:visible')
      .first()
      .boundingBox())!;
    const s = (await page
      .locator('[data-score-head="speed"]:visible')
      .first()
      .boundingBox())!;
    const mid = (a.x + a.width / 2 + s.x + s.width / 2) / 2;
    expect(Math.abs(text.x + text.width / 2 - mid)).toBeLessThanOrEqual(2);
    expect(cell.width).toBe(120);
  });

  test("custom model subtitle has no 'Not scored' and no stray period", async ({
    page,
  }) => {
    await openModels(page);
    const sub = row(page, UNRATED_ID);
    await expect(sub).toContainText("Added from the models folder");
    await expect(sub.locator("[data-facts]")).toHaveText("640 MB");
    await expect(sub).not.toContainText("Not scored");
    await expect(sub).not.toContainText(".,");
  });

  test("the sidebar shows the model state as a dot and the name", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1100, height: 900 });
    await installModelApp(page);
    await page.goto("/");
    const dot = page.locator("nav [data-status]");
    await expect(dot).toHaveCount(1);
    expect(Math.round((await dot.boundingBox())!.width)).toBe(6);
    await expect(dot).toHaveAttribute("aria-label", /.+/);
    await expect(dot).toHaveAttribute("title", /.+/);
    const name = page.locator("nav button[aria-haspopup]");
    // The dot sits beside the name; there is no caption above it.
    await expect(name.locator("[data-status]")).toHaveCount(1);
    await expect(page.locator("nav", { hasText: "Current Model" })).toHaveCount(
      0,
    );
    await expect(name).toContainText("Parakeet Unified English 0.6B");
    // One line; a long name ends in an ellipsis and shows whole on hover.
    const text = name.locator("span.truncate");
    await expect(text).toHaveAttribute(
      "title",
      "Parakeet Unified English 0.6B",
    );
    expect((await text.boundingBox())!.height).toBeLessThanOrEqual(16);
    await expect(name).not.toContainText("Not Loaded");
  });

  test("the sidebar model menu's Active sits on the model name's line", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1100, height: 900 });
    await installModelApp(page);
    await page.goto("/");
    await page.locator("nav button[aria-haspopup]").click();
    const active = page.locator("[data-model-active]");
    await expect(active).toBeVisible();
    // The first line's text baseline of each: a zero-size inline box put
    // first sits on it. A long name wraps (fonts differ by system), and Active
    // belongs on its first line, so the name is also measured squeezed to wrap.
    const measure = (wrap: boolean) =>
      active.evaluate((label, wrap) => {
        const baseline = (el: Element) => {
          const probe = document.createElement("span");
          probe.style.cssText = "display:inline-block;width:0;height:0";
          el.prepend(probe);
          const y = probe.getBoundingClientRect().top;
          probe.remove();
          return y;
        };
        const row = label.parentElement!;
        const name = row.firstElementChild!.firstElementChild as HTMLElement;
        const width = name.style.width;
        if (wrap) name.style.width = "10em";
        const lines = Math.round(
          name.getBoundingClientRect().height /
            parseFloat(getComputedStyle(name).lineHeight),
        );
        const out = { lines, name: baseline(name), active: baseline(label) };
        name.style.width = width;
        return out;
      }, wrap);
    for (const wrap of [false, true]) {
      const b = await measure(wrap);
      if (wrap) expect(b.lines, JSON.stringify(b)).toBeGreaterThan(1);
      expect(
        Math.abs(b.name - b.active),
        JSON.stringify(b),
      ).toBeLessThanOrEqual(1);
    }
  });

  test("pop-ups of near-equal width in one group share a left edge", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1100, height: 900 });
    await installModelApp(page);
    await page.goto("/");
    await sidebarItem(page, "History").click();
    const popups = page.locator(
      'section button[aria-expanded]:has(svg path[d^="M8 9.5l4-4"])',
    );
    await expect(popups).toHaveCount(2);
    const a = (await popups.nth(0).boundingBox())!;
    const b = (await popups.nth(1).boundingBox())!;
    expect(Math.abs(a.x - b.x)).toBeLessThanOrEqual(1);
    expect(Math.abs(a.width - b.width)).toBeLessThanOrEqual(1);
  });

  test("slider values sit on the slider's line at a fixed width", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1100, height: 900 });
    await installModelApp(page);
    await page.goto("/");
    await sidebarItem(page, "General").click();
    const slider = page.getByRole("slider", { name: "Hold Threshold" });
    const input = (await slider.boundingBox())!;
    const value = page
      .locator("div.group\\/row", { hasText: "Hold Threshold" })
      .first()
      .getByTestId("slider-value");
    const v = (await value.boundingBox())!;
    expect(
      Math.abs(input.y + input.height / 2 - (v.y + v.height / 2)),
    ).toBeLessThanOrEqual(3);
    expect(v.x).toBeGreaterThan(input.x + input.width - 1);
    const rowBox = (await page
      .locator("div.group\\/row", { hasText: "Hold Threshold" })
      .first()
      .boundingBox())!;
    expect(rowBox.height).toBeLessThan(60);
    // The track keeps its width and place when the value changes.
    await slider.focus();
    await slider.press("ArrowRight");
    const after = (await slider.boundingBox())!;
    expect(after.x).toBe(input.x);
    expect(after.width).toBe(input.width);
  });
});

test("every row's text on the Models page starts at the model names", async ({
  page,
}) => {
  await openModels(page);
  // Where an element's text starts, measured on the text, not the box.
  const textLeft = (loc: ReturnType<Page["locator"]>) =>
    loc.evaluate((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      return range.getBoundingClientRect().left;
    });
  const nameLeft = await textLeft(
    row(page, READY_ID()).locator("[data-mark] + div > div").first(),
  );
  const others = {
    "All N Models": page.getByText(/^All \d+ Models?$/),
    "Add From Hugging Face": page.getByText("Add From Hugging Face", {
      exact: true,
    }),
    "Hugging Face Token": page.getByRole("heading", {
      name: "Hugging Face Token",
    }),
    Language: page.getByRole("heading", { name: "Language", exact: true }),
    "Keep the Model Loaded": page.getByRole("heading", {
      name: "Keep the Model Loaded",
    }),
  };
  for (const [name, loc] of Object.entries(others)) {
    const left = await textLeft(loc.first());
    expect(Math.abs(left - nameLeft), name).toBeLessThan(1);
  }
});
