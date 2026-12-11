import { test, expect, type Page } from "@playwright/test";
import { installModelApp } from "./modelFixtures";
import { DEFAULT_SETTINGS } from "./tauriMock";

// Every settings page, checked for the ragged edges System Settings never
// has: within one group, the pop-up buttons and shortcut fields start at the
// same x, and every trailing control (those plus switches) ends at the same x.

const PAGES = [
  "General",
  "History",
  "Transcribe Files",
  "Dictionary",
  "Models",
  "Proofreading",
  "Recording",
  "Typing",
  "Appearance",
  "Beta",
  "Debug",
  "About",
];

interface Misfit {
  group: string;
  edge: "leading" | "trailing";
  controls: string[];
}

/** Groups whose controls don't share an edge, with each control's x. */
const misfits = (page: Page) =>
  page.evaluate(() => {
    const out: Misfit[] = [];
    const visible = (el: Element) => {
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    };
    const name = (el: Element) =>
      (el.getAttribute("aria-label") || el.textContent || el.tagName)
        .trim()
        .slice(0, 40);
    for (const section of document.querySelectorAll("section")) {
      const group =
        section.querySelector("h2")?.textContent?.trim() || "(untitled group)";
      const rows = section.querySelector(".inset-rows");
      if (!rows) continue;
      const values = [...rows.querySelectorAll("[data-value-control]")].filter(
        visible,
      );
      const lefts = values.map((el) => el.getBoundingClientRect().left);
      if (lefts.length > 1 && Math.max(...lefts) - Math.min(...lefts) > 0.5) {
        out.push({
          group,
          edge: "leading",
          controls: values.map((el, i) => `${name(el)} @ ${lefts[i]}`),
        });
      }
      // A row whose trailing side is one button, pop-up or field starts it
      // where the group's other single controls start.
      const singles = [...rows.querySelectorAll('[class~="group/row"]')]
        .map((row) => {
          const slot = row.lastElementChild;
          if (!slot || row.childElementCount !== 2) return null;
          const boxed = [
            ...slot.querySelectorAll("[data-push], [data-value-control]"),
          ].filter(visible);
          return boxed.length === 1 ? boxed[0] : null;
        })
        .filter((el): el is Element => el !== null);
      const starts = singles.map((el) => el.getBoundingClientRect().left);
      if (
        starts.length > 1 &&
        Math.max(...starts) - Math.min(...starts) > 0.5
      ) {
        out.push({
          group,
          edge: "leading",
          controls: singles.map((el, i) => `${name(el)} @ ${starts[i]}`),
        });
      }
      const trailing = [
        ...values,
        ...rows.querySelectorAll('[role="switch"]'),
      ].filter(visible);
      const rights = trailing.map((el) => el.getBoundingClientRect().right);
      if (
        rights.length > 1 &&
        Math.max(...rights) - Math.min(...rights) > 0.5
      ) {
        out.push({
          group,
          edge: "trailing",
          controls: trailing.map((el, i) => `${name(el)} @ ${rights[i]}`),
        });
      }
    }
    return out;
  });

const open = async (page: Page, settings: Record<string, unknown> = {}) => {
  await installModelApp(page, {
    settings: {
      post_process_enabled: true,
      debug_mode: true,
      ...settings,
    },
  });
  await page.setViewportSize({ width: 880, height: 680 });
  await page.goto("/");
};

const visit = async (page: Page, label: string) => {
  await page.getByRole("button", { name: label, exact: true }).first().click();
  await page.evaluate(() => document.fonts.ready);
  // Widths settle after one measure-and-report pass.
  await page.waitForTimeout(300);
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

test.describe("settings controls line up", () => {
  for (const label of PAGES) {
    test(`${label}: shared edges in every group`, async ({ page }) => {
      await open(page);
      await visit(page, label);
      expect(await misfits(page)).toEqual([]);
      for (const tab of (await tabNames(page)).slice(1)) {
        await openTab(page, tab);
        expect(await misfits(page), tab).toEqual([]);
      }
    });
  }

  test("a changed or long shortcut still lines up with its group", async ({
    page,
  }) => {
    await open(page, {
      bindings: {
        ...DEFAULT_SETTINGS.bindings,
        transcribe: {
          ...DEFAULT_SETTINGS.bindings.transcribe,
          current_binding: "ctrl+alt+shift+space",
        },
      },
    });
    await visit(page, "General");
    expect(await misfits(page)).toEqual([]);
  });
});

/**
 * Runs in the page: rows whose trailing side holds two or more text controls
 * (pop-ups, push buttons) of different sizes. Side by side they read as a
 * pair, so they share a width and a height; a lone extra action belongs in an
 * icon button.
 */
const unevenPairs = (page: Page) =>
  page.evaluate(() => {
    const out: string[] = [];
    const visible = (el: Element) => {
      const r = el.getBoundingClientRect();
      return r.width > 0 && r.height > 0;
    };
    for (const row of document.querySelectorAll('[class~="group/row"]')) {
      const slot = row.lastElementChild;
      if (!slot || row.childElementCount < 2) continue;
      const controls = [...slot.querySelectorAll("button")].filter(
        (b) => visible(b) && (b.textContent ?? "").trim().length > 0,
      );
      if (controls.length < 2) continue;
      const rects = controls.map((b) => b.getBoundingClientRect());
      const spread = (k: "width" | "height") =>
        Math.max(...rects.map((r) => r[k])) -
        Math.min(...rects.map((r) => r[k]));
      if (spread("width") > 0.5 || spread("height") > 0.5) {
        out.push(
          controls
            .map(
              (b, i) =>
                `"${(b.textContent ?? "").trim().slice(0, 30)}" ${Math.round(rects[i].width)}x${Math.round(rects[i].height)}`,
            )
            .join(" beside "),
        );
      }
    }
    return out;
  });

test.describe("controls side by side in one row match", () => {
  for (const label of PAGES) {
    test(`${label}: no row pairs a short control with a long one`, async ({
      page,
    }) => {
      await open(page, { ask_when_unsure: true });
      await visit(page, label);
      expect(await unevenPairs(page)).toEqual([]);
      for (const tab of (await tabNames(page)).slice(1)) {
        await openTab(page, tab);
        expect(await unevenPairs(page), tab).toEqual([]);
      }
    });
  }
});
