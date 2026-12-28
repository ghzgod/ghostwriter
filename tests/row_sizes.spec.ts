import { test, expect, type Page } from "./test";
import { installModelApp } from "./modelFixtures";

/**
 * Settings rows come in fixed sizes (see .row-1 to .row-3 in App.css):
 * - every row in a settings card says which one it is (data-row-size);
 * - a row-1 is exactly 44px, a row-2 52px and a row-3 68px, on every page, and no
 *   text spills out of its row;
 * - a card's rows put their titles at one x, and on the Models page every
 *   title does (model names, All N Models, Language, the token row...).
 */

const VIEWPORTS = [
  { name: "840", width: 840, height: 640 },
  { name: "1280", width: 1280, height: 900 },
];
const SCHEMES = ["light", "dark"] as const;
/** Pages with no settings cards. */
const SKIP = ["History", "Transcribe Files"];

interface Report {
  problems: string[];
}

/** Runs in the page: measures every settings card's rows. */
function measureRows(isModels: boolean): Report {
  const problems: string[] = [];
  const visible = (el: Element) => {
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  };
  const text = (el: Element) =>
    (el.textContent ?? "").replace(/\s+/g, " ").trim().slice(0, 50);
  const textNodes = (root: Element) => {
    const out: Text[] = [];
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      if ((n.textContent ?? "").trim()) out.push(n as Text);
    }
    return out;
  };
  const rangeRect = (node: Text) => {
    const range = document.createRange();
    range.selectNodeContents(node);
    return range.getBoundingClientRect();
  };
  /** The row's title: its first text outside a push button or field. */
  const title = (row: Element): Text | null => {
    for (const node of textNodes(row)) {
      const parent = node.parentElement;
      if (!parent || !visible(parent)) continue;
      const holder = parent.closest(
        'button, input, select, [role="combobox"], [role="switch"], [role="tooltip"]',
      );
      if (holder && holder !== row && row.contains(holder)) continue;
      return node;
    }
    return null;
  };

  const titleLefts: { where: string; left: number }[] = [];
  for (const card of document.querySelectorAll(".inset-rows")) {
    if (!visible(card)) continue;
    const kids = Array.from(card.children).filter(visible);
    for (const kid of kids) {
      // A wrapper (an expandable row, a row with a note) is fine when the
      // row inside it is tagged.
      if (
        !kid.hasAttribute("data-row-size") &&
        !kid.querySelector("[data-row-size]")
      )
        problems.push(`untagged row: "${text(kid)}"`);
    }
    const rows = Array.from(card.querySelectorAll("[data-row-size]")).filter(
      visible,
    );
    const modelCard = rows.some((r) => r.hasAttribute("data-place"));
    const lefts: { where: string; left: number; depth: string }[] = [];
    for (const row of rows) {
      const size = row.getAttribute("data-row-size");
      const box = row.getBoundingClientRect();
      const label = `"${text(row)}"`;
      if (size === "1" && Math.abs(box.height - 44) > 0.01)
        problems.push(`row-1 is ${box.height}px, not 44: ${label}`);
      else if (size === "2" && Math.abs(box.height - 52) > 0.01)
        problems.push(`row-2 is ${box.height}px, not 52: ${label}`);
      else if (size === "3" && Math.abs(box.height - 68) > 0.01)
        problems.push(`row-3 is ${box.height}px, not 68: ${label}`);
      else if (!["1", "2", "3", "free"].includes(size ?? ""))
        problems.push(`bad data-row-size "${size}": ${label}`);
      for (const node of textNodes(row)) {
        const parent = node.parentElement;
        if (!parent || !visible(parent)) continue;
        if (getComputedStyle(parent).visibility === "hidden") continue;
        const r = rangeRect(node);
        if (r.height === 0) continue;
        if (r.top < box.top - 0.5 || r.bottom > box.bottom + 0.5)
          problems.push(
            `text leaves its row vertically: "${(node.textContent ?? "").trim().slice(0, 40)}" in ${label}`,
          );
      }
      const t = title(row);
      // A nested row (a word inside a folder) indents on purpose, so it
      // lines up with the other rows at its own depth.
      const depth = (row as HTMLElement).dataset.rowDepth ?? "0";
      if (t) lefts.push({ where: label, left: rangeRect(t).left, depth });
    }
    if (modelCard) continue;
    titleLefts.push(...lefts);
    if (!isModels) {
      for (const l of lefts) {
        const first = lefts.find((o) => o.depth === l.depth)!;
        if (Math.abs(l.left - first.left) > 1)
          problems.push(
            `title x ${l.left} differs from ${first.left} (${first.where}): ${l.where}`,
          );
      }
    }
  }
  if (isModels) {
    // Model rows join the page-wide check.
    const names = Array.from(document.querySelectorAll("[data-place]"))
      .filter(visible)
      .map((r) => {
        const t = title(r);
        return t ? { where: `"${text(r)}"`, left: rangeRect(t).left } : null;
      })
      .filter((x): x is { where: string; left: number } => x !== null);
    const all = [...titleLefts, ...names];
    const first = all[0];
    for (const l of all) {
      if (Math.abs(l.left - first.left) > 1)
        problems.push(
          `Models title x ${l.left} differs from ${first.left} (${first.where}): ${l.where}`,
        );
    }
  }
  return { problems };
}

const tabNames = (page: Page) =>
  page
    .locator('[role="tablist"] [role="tab"]')
    .evaluateAll((els) => els.map((e) => e.textContent?.trim() ?? ""));

test.describe("settings row sizes", () => {
  for (const vp of VIEWPORTS) {
    for (const scheme of SCHEMES) {
      test(`every page, ${vp.name}px, ${scheme}`, async ({ page }) => {
        test.setTimeout(180_000);
        await page.emulateMedia({ colorScheme: scheme });
        await page.setViewportSize({ width: vp.width, height: vp.height });
        // Invented words in two folders, so folder header rows are measured too.
        await installModelApp(page, {
          everyRowChanged: true,
          settings: {
            custom_words: ["Zorbel", "Quantix", "Velmora"],
            dictionary_folders: [
              { name: "Tools", words: ["Zorbel"], collapsed: false },
              { name: "Places", words: ["Velmora"], collapsed: true },
            ],
          },
        });
        await page.goto("/");
        await page.locator("p[title]").first().waitFor();
        const labels = (
          await page
            .locator("p[title]")
            .evaluateAll((els) =>
              els.map((e) => e.getAttribute("title") ?? "").filter(Boolean),
            )
        ).filter((l) => !SKIP.includes(l));
        expect(labels.length).toBeGreaterThan(5);

        const problems: string[] = [];
        let rowsSeen = 0;
        const check = async (where: string, isModels: boolean) => {
          await page.evaluate(() => document.fonts.ready);
          await page.waitForTimeout(150);
          const r = await page.evaluate(measureRows, isModels);
          rowsSeen += await page.locator("[data-row-size]").count();
          problems.push(...r.problems.map((p) => `${where}: ${p}`));
        };
        for (const label of labels) {
          await page.locator(`p[title="${label}"]`).first().click();
          const isModels = label === "Models";
          await check(label, isModels);
          const tabs = await tabNames(page);
          for (const tab of tabs) {
            await page.getByRole("tab", { name: tab, exact: true }).click();
            await check(`${label} / ${tab}`, false);
          }
        }
        expect(rowsSeen).toBeGreaterThan(50);
        expect(problems, problems.join("\n")).toEqual([]);
      });
    }
  }
});
