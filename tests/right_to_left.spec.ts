import { type Locator } from "@playwright/test";
import { test, expect } from "./test";
import { speechModels } from "./modelFixtures";
import { emitTauriEvent, installTauriMock, waitForListener } from "./tauriMock";

const FOLDER = "Quillmark words for the very long and winding workshop notes";
const PATTERN = {
  name: "Site",
  said: "{name} at {site}",
  typed: "{name}@{site}",
  parts: [],
  spoken_symbols: true,
  lowercase: false,
  only_when: [],
  enabled: true,
  is_regex: false,
};

/** Where the first and last visible letters of `el` are painted. */
const letters = (el: Locator) =>
  el.evaluate((node) => {
    const walk = document.createTreeWalker(node, NodeFilter.SHOW_TEXT);
    const spots: number[] = [];
    while (walk.nextNode()) {
      const text = walk.currentNode as Text;
      for (let i = 0; i < text.length; i++) {
        if (!text.data[i].trim()) continue;
        const range = document.createRange();
        range.setStart(text, i);
        range.setEnd(text, i + 1);
        spots.push(range.getBoundingClientRect().left);
      }
    }
    const box = node.getBoundingClientRect();
    return { spots, left: box.left, right: box.right };
  });

const ascending = (spots: number[]) =>
  spots.every((x, i) => i === 0 || x >= spots[i - 1]);

for (const language of ["ar", "he"]) {
  test(`${language}: English in the Dictionary reads from its beginning`, async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: {
        app_language: language,
        custom_words: ["Quillmark"],
        dictionary_folders: [
          { name: FOLDER, words: ["Quillmark"], collapsed: false },
        ],
        spoken_patterns: [PATTERN],
      },
    });
    await page.setViewportSize({ width: 840, height: 640 });
    await page.goto("/");
    await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
    await page.locator("p[title]", { hasText: /القاموس|מילון/ }).click();

    const folder = page.getByText(FOLDER, { exact: true });
    await expect(folder).toBeVisible();
    const name = await letters(folder);
    expect(name.spots[0]).toBeGreaterThanOrEqual(name.left - 1);

    await page.getByRole("tab").nth(3).click();
    const row = page.locator('[data-row-size="2"]', { hasText: "Site" });
    const [said, typed] = [
      row.locator('span[dir="auto"]').nth(1),
      row.locator('span[dir="auto"]').nth(2),
    ];
    await expect(said).toHaveText("name at site");
    await expect(typed).toHaveText("name@site");
    for (const shape of [said, typed])
      expect(ascending((await letters(shape)).spots)).toBe(true);
    // The arrow points on, from what is said to what is typed.
    await expect(row.locator("svg").first()).toHaveCSS("rotate", "180deg");

    await row.locator("button").first().click();
    const input = page.locator(`input[value="${PATTERN.said}"]`).first();
    await expect(input).toHaveCSS("direction", "ltr");
  });
}

for (const language of ["en", "ar"]) {
  test(`${language}: a shown key stays clear of the button that hides it`, async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: { app_language: language, hf_token: "hf_quillmark" },
    });
    await page.goto("/");
    await page.locator("p[title]", { hasText: /النماذج|^Models/ }).click();
    const field = page.locator("input.font-mono");
    const eye = page.locator("div.relative > input.font-mono + button");
    await eye.click();
    await expect(field).toHaveAttribute("type", "text");
    for (const value of ["hf_quillmark", ""]) {
      await field.fill(value);
      const [box, button, pad] = [
        (await field.boundingBox())!,
        (await eye.boundingBox())!,
        await field.evaluate((el) => {
          const style = getComputedStyle(el);
          return [
            parseFloat(style.paddingLeft),
            parseFloat(style.paddingRight),
          ];
        }),
      ];
      const [from, to] = [box.x + pad[0], box.x + box.width - pad[1]];
      expect(button.x >= to || button.x + button.width <= from).toBe(true);
      expect(Math.min(...pad)).toBe(8);
    }
  });
}

for (const language of ["en", "he"]) {
  test(`${language}: a search stays clear of its magnifying glass`, async ({
    page,
  }) => {
    await installTauriMock(page, { settings: { app_language: language } });
    await page.goto("/");
    await page.locator("p[title]", { hasText: /היסטוריה|^History/ }).click();
    const field = page.locator("input[type=search]").first();
    const icon = page.locator("div.relative > svg").first();
    for (const value of ["", "quillmark", "\u05DE\u05D9\u05DC\u05D9\u05DD"]) {
      await field.fill(value);
      const box = (await field.boundingBox())!;
      const glass = (await icon.boundingBox())!;
      const pad = await field.evaluate((el) => {
        const style = getComputedStyle(el);
        return [parseFloat(style.paddingLeft), parseFloat(style.paddingRight)];
      });
      const [from, to] = [box.x + pad[0], box.x + box.width - pad[1]];
      expect(glass.x + glass.width <= from || glass.x >= to).toBe(true);
    }
  });
}

test("sizes keep their number first in a right-to-left page", async ({
  page,
}) => {
  await installTauriMock(page, {
    settings: { app_language: "ar" },
    commands: { get_available_models: speechModels() },
  });
  await page.goto("/");
  await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
  await page.locator("p[title]", { hasText: "النماذج" }).click();
  const line = page.locator("[data-row] span", { hasText: /\d.*[MG]B/ });
  await expect(line.first()).toBeVisible();
  const spots = await line.evaluateAll((els) =>
    els.map((el) => {
      const text = el.firstChild as Text;
      const at = (i: number) => {
        const range = document.createRange();
        range.setStart(text, i);
        range.setEnd(text, i + 1);
        return range.getBoundingClientRect().left;
      };
      const unit = text.data.search(/[MG]B/);
      return at(unit) - at(unit - 2);
    }),
  );
  expect(spots.length).toBeGreaterThan(0);
  for (const gap of spots) expect(gap).toBeGreaterThan(0);
});

test("English words said in a right-to-left app end with their period", async ({
  page,
}) => {
  await installTauriMock(page, { settings: { app_language: "he" } });
  await page.goto("/src/overlay/index.html");
  for (const name of ["show-overlay", "stream-text-event"])
    await waitForListener(page, name);
  await emitTauriEvent(page, "show-overlay", "streaming");
  await emitTauriEvent(page, "stream-text-event", {
    committed: "Some final words. Then more of them",
    tentative: "",
  });
  const text = page.locator(".stext-cap p .paced");
  await expect(text).toContainText("words. Then more");
  // The bar runs right to left; the words in it follow their own language.
  await expect(page.locator(".stext-cap")).toHaveCSS("direction", "rtl");
  await expect(page.locator(".stext-cap p")).toHaveCSS("direction", "ltr");
  const { spots } = await letters(text);
  expect(ascending(spots)).toBe(true);
});

for (const [language, name] of [
  ["ar", "Tech"],
  ["en", "\u05DE\u05D9\u05DC\u05D9\u05DD"],
]) {
  test(`${language}: a short folder name in the other direction stays by its icon`, async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: {
        app_language: language,
        custom_words: ["Quillmark"],
        dictionary_folders: [{ name, words: ["Quillmark"], collapsed: false }],
      },
    });
    await page.goto("/");
    await page.locator("p[title]", { hasText: /القاموس|^Dictionary/ }).click();
    const folder = page.getByText(name, { exact: true });
    await expect(folder).toBeVisible();
    const gap = await folder.evaluate((el) => {
      const range = document.createRange();
      range.selectNodeContents(el);
      const text = range.getBoundingClientRect();
      // The folder icon comes before the name, whichever way the page reads.
      const rtl = getComputedStyle(el.parentElement!).direction === "rtl";
      const before = [...el.parentElement!.querySelectorAll("svg")]
        .map((svg) => svg.getBoundingClientRect())
        .map((box) => (rtl ? box.left - text.right : text.left - box.right));
      return Math.min(...before.filter((space) => space >= 0));
    });
    expect(gap).toBeLessThan(30);
  });
}
