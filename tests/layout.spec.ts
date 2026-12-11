import { test, expect, type Page } from "@playwright/test";
import { installTauriMock } from "./tauriMock";
import { installModelApp } from "./modelFixtures";

/**
 * Layout checks over rendered geometry: repeated rows must line their text up
 * in columns, and no text may be clipped or overlap its siblings. Every
 * sidebar section runs at two widths in both colour schemes, and every
 * Dropdown plus the language picker is opened and checked too.
 */

// The window's smallest allowed size (MAIN_WINDOW_MIN_SIZE in utils.rs) and a
// roomy one. The window cannot get narrower than 840px, so phone widths would
// only test layouts nobody can see.
const VIEWPORTS = [
  { name: "840", width: 840, height: 640 },
  { name: "1280", width: 1280, height: 900 },
];
const SCHEMES = ["light", "dark"] as const;

/**
 * Misalignments that exist today and are not fixed yet. An entry silences a
 * finding whose section matches and whose message contains `match`. Keep each
 * one commented with what it is.
 */
const KNOWN_ISSUES: { section: string; match: string; why: string }[] = [];

interface Finding {
  kind: "column" | "clipped" | "overlap" | "offscreen";
  where: string;
  detail: string;
}

/** Runs in the page. Measures rendered text geometry and returns findings. */
function scanLayout(): Finding[] {
  const TOL = 1;
  const findings: Finding[] = [];

  const label = (el: Element): string => {
    const parts: string[] = [];
    let cur: Element | null = el;
    for (let i = 0; cur && cur !== document.body && i < 3; i++) {
      const cls = (typeof cur.className === "string" ? cur.className : "")
        .split(/\s+/)
        .filter(Boolean)
        .slice(0, 3)
        .join(".");
      const idx = cur.parentElement
        ? Array.from(cur.parentElement.children).indexOf(cur) + 1
        : 1;
      parts.unshift(
        `${cur.tagName.toLowerCase()}${cls ? "." + cls : ""}:nth-child(${idx})`,
      );
      cur = cur.parentElement;
    }
    return parts.join(" > ");
  };

  const visible = (el: Element): boolean => {
    const r = el.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) return false;
    for (let c: Element | null = el; c; c = c.parentElement) {
      const s = getComputedStyle(c);
      if (s.display === "none" || s.visibility === "hidden") return false;
      if (c.getAttribute("aria-hidden") === "true" && s.position === "absolute")
        return false;
    }
    return true;
  };

  /** Union of the rendered rects of an element's own text nodes. */
  const textRect = (el: Element): DOMRect | null => {
    let left = Infinity,
      right = -Infinity,
      top = Infinity,
      bottom = -Infinity;
    for (const n of Array.from(el.childNodes)) {
      if (n.nodeType !== Node.TEXT_NODE || !n.textContent?.trim()) continue;
      const range = document.createRange();
      range.selectNodeContents(n);
      for (const r of Array.from(range.getClientRects())) {
        if (r.width === 0) continue;
        left = Math.min(left, r.left);
        right = Math.max(right, r.right);
        top = Math.min(top, r.top);
        bottom = Math.max(bottom, r.bottom);
      }
    }
    return left === Infinity
      ? null
      : new DOMRect(left, top, right - left, bottom - top);
  };

  // Text inside a control nested in the row (a dropdown, a field) belongs to
  // that control, whose width is its own; only the row's own text is a column.
  const nestedControl = (e: Element, row: Element) => {
    for (let c: Element | null = e; c && c !== row; c = c.parentElement) {
      if (
        c.matches(
          "button, input, select, textarea, [role=switch], [role=checkbox]",
        )
      )
        return true;
    }
    return false;
  };

  const leaves = (row: Element) =>
    Array.from(row.querySelectorAll("*"))
      .filter((e) => e.tagName !== "SCRIPT" && e.tagName !== "STYLE")
      .filter(visible)
      .filter((e) => !nestedControl(e, row))
      .map((e) => ({ el: e, rect: textRect(e) }))
      .filter((l): l is { el: Element; rect: DOMRect } => l.rect !== null);

  // 1. Columns across stacked sibling rows.
  const seenParents = new Set<Element>();
  for (const parent of Array.from(document.querySelectorAll("body *"))) {
    if (seenParents.has(parent) || !visible(parent)) continue;
    seenParents.add(parent);
    const kids = Array.from(parent.children).filter(visible);
    if (kids.length < 2) continue;
    const rects = kids.map((k) => k.getBoundingClientRect());
    // Stacked rows: same left edge, each below the last. Skips chip strips
    // and grids.
    const stacked = rects.every(
      (r, i) =>
        Math.abs(r.left - rects[0].left) <= TOL &&
        (i === 0 || r.top >= rects[i - 1].bottom - 1),
    );
    if (!stacked) continue;
    // Group rows by structure: tag plus the tags of their text leaves.
    const groups = new Map<string, Element[]>();
    kids.forEach((k) => {
      const ls = leaves(k);
      if (!ls.length) return;
      const sig =
        k.tagName +
        "|" +
        ls.map((l) => l.el.tagName + "." + l.el.className).join(",");
      groups.set(sig, [...(groups.get(sig) ?? []), k]);
    });
    for (const rows of groups.values()) {
      if (rows.length < 2) continue;
      const cols = rows.map(leaves);
      for (let c = 0; c < cols[0].length; c++) {
        const starts = cols.map((l) => l[c].rect.left);
        const ends = cols.map((l) => l[c].rect.right);
        const spread = (xs: number[]) => Math.max(...xs) - Math.min(...xs);
        if (spread(starts) <= TOL || spread(ends) <= TOL) continue;
        // A column whose text is centred is aligned on its midpoint.
        const mids = cols.map((l) => l[c].rect.left + l[c].rect.width / 2);
        if (spread(mids) <= TOL) continue;
        const sample = rows
          .slice(0, 6)
          .map(
            (_, i) =>
              `"${cols[i][c].el.textContent?.trim().slice(0, 24)}" ${cols[i][c].rect.left.toFixed(1)}-${cols[i][c].rect.right.toFixed(1)}`,
          )
          .join("; ");
        findings.push({
          kind: "column",
          where: label(parent),
          detail: `column ${c + 1} of ${rows.length} rows: start spread ${spread(starts).toFixed(1)}px, end spread ${spread(ends).toFixed(1)}px (${sample})`,
        });
      }
    }
  }

  // 2. Clipped text, unless it truncates on purpose.
  for (const el of Array.from(document.querySelectorAll("body *"))) {
    if (!visible(el) || !textRect(el)) continue;
    const s = getComputedStyle(el);
    if (s.textOverflow === "ellipsis" || s.display === "inline") continue;
    if (el.scrollWidth > el.clientWidth + 1 && el.clientWidth > 1) {
      findings.push({
        kind: "clipped",
        where: label(el),
        detail: `scrollWidth ${el.scrollWidth} > clientWidth ${el.clientWidth} ("${el.textContent?.trim().slice(0, 30)}")`,
      });
    }
  }

  // 3. Sibling text elements that overlap.
  for (const parent of Array.from(document.querySelectorAll("body *"))) {
    if (!visible(parent)) continue;
    const kids = Array.from(parent.children)
      .filter(visible)
      .map((e) => ({ el: e, rect: textRect(e) }))
      .filter((k): k is { el: Element; rect: DOMRect } => k.rect !== null);
    for (let i = 0; i < kids.length; i++) {
      for (let j = i + 1; j < kids.length; j++) {
        const a = kids[i].rect,
          b = kids[j].rect;
        const ox = Math.min(a.right, b.right) - Math.max(a.left, b.left);
        const oy = Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top);
        if (ox > TOL && oy > TOL) {
          findings.push({
            kind: "overlap",
            where: label(parent),
            detail: `"${kids[i].el.textContent?.trim().slice(0, 20)}" overlaps "${kids[j].el.textContent?.trim().slice(0, 20)}" by ${ox.toFixed(1)}x${oy.toFixed(1)}px`,
          });
        }
      }
    }
  }
  // 4. Anything that runs past the box that holds it: the window, or the
  // nearest ancestor that clips or scrolls (a row too wide for a narrow
  // window). A deliberate sideways scroller (overflow-x scrolls while
  // overflow-y does not) may run on. Only the outermost offender is reported.
  const bounds = (el: Element): { left: number; right: number } | null => {
    for (let p = el.parentElement; p; p = p.parentElement) {
      const s = getComputedStyle(p);
      if (s.overflowX === "visible") continue;
      const sideways =
        (s.overflowX === "auto" || s.overflowX === "scroll") &&
        s.overflowY !== "auto" &&
        s.overflowY !== "scroll";
      if (sideways) return null;
      const r = p.getBoundingClientRect();
      const left = r.left + p.clientLeft;
      return { left, right: left + p.clientWidth };
    }
    return { left: 0, right: document.documentElement.clientWidth };
  };
  const spill = (el: Element): string | null => {
    const r = el.getBoundingClientRect();
    if (r.width === 0) return null;
    const b = bounds(el);
    if (!b || (r.right <= b.right + TOL && r.left >= b.left - TOL)) return null;
    return `${r.left.toFixed(1)}-${r.right.toFixed(1)} outside ${b.left.toFixed(1)}-${b.right.toFixed(1)}`;
  };
  for (const el of Array.from(document.querySelectorAll("body *"))) {
    if (!visible(el)) continue;
    const s = getComputedStyle(el);
    if (s.position === "fixed") continue;
    const d = spill(el);
    if (!d || (el.parentElement && spill(el.parentElement))) continue;
    findings.push({
      kind: "offscreen",
      where: label(el),
      detail: `${d} ("${el.textContent?.trim().slice(0, 30)}")`,
    });
  }
  return findings;
}

async function sectionLabels(page: Page): Promise<string[]> {
  return page
    .locator("p[title]")
    .evaluateAll((els) =>
      els.map((e) => e.getAttribute("title") ?? "").filter(Boolean),
    );
}

const SETTINGS = { post_process_enabled: true, debug_mode: true };

async function open(page: Page, width: number, height: number) {
  await page.setViewportSize({ width, height });
  await installTauriMock(page, { settings: SETTINGS });
  await page.goto("/");
  await page.locator("p[title]").first().waitFor();
}

async function report(
  page: Page,
  section: string,
  vp: string,
  scheme: string,
  state: string,
): Promise<string[]> {
  const found = await page.evaluate(scanLayout);
  return found
    .filter(
      (f) =>
        !KNOWN_ISSUES.some(
          (k) =>
            k.section === section && (f.where + f.detail).includes(k.match),
        ),
    )
    .map(
      (f) =>
        `[${f.kind}] section=${section} viewport=${vp} scheme=${scheme} state=${state}\n    at ${f.where}\n    ${f.detail}`,
    );
}

/** Opens each menu trigger in turn, scans with it open, and closes it. */
async function scanMenus(
  page: Page,
  section: string,
  vp: string,
  scheme: string,
): Promise<string[]> {
  const out: string[] = [];
  const triggers = [
    {
      name: "dropdown",
      loc: page.locator(
        'button[aria-expanded="false"]:has(svg path[d^="M8 9.5l4-4"])',
      ),
    },
    {
      name: "language picker",
      loc: page.locator(
        'button[aria-expanded="false"][aria-label="Add a language"]',
      ),
    },
  ];
  for (const { name, loc } of triggers) {
    const n = await loc.count();
    for (let i = 0; i < n; i++) {
      // Each open changes the locator's match set, so re-resolve by index
      // after the previous menu closed (the trigger is expanded=false again).
      const trigger = loc.nth(i);
      if (!(await trigger.isVisible()) || !(await trigger.isEnabled()))
        continue;
      await trigger.scrollIntoViewIfNeeded();
      await trigger.click();
      await page.waitForTimeout(80);
      if (name === "language picker") {
        // The picker only lists a few rows until a search narrows them.
        await expect(
          page.getByRole("button", { name: /Albanian|Shqip/ }),
        ).toBeVisible();
      }
      out.push(
        ...(await report(page, section, vp, scheme, `${name} #${i + 1} open`)),
      );
      await page.keyboard.press("Escape");
      await page.mouse.click(2, 2);
      await page.waitForTimeout(40);
    }
  }
  return out;
}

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

test.describe("layout alignment", () => {
  for (const vp of VIEWPORTS) {
    for (const scheme of SCHEMES) {
      test(`all sections, ${vp.name}px, ${scheme}`, async ({ page }) => {
        test.setTimeout(180_000);
        await page.emulateMedia({ colorScheme: scheme });
        await open(page, vp.width, vp.height);
        const labels = await sectionLabels(page);
        expect(labels.length).toBeGreaterThan(5);

        const problems: string[] = [];
        for (const label of labels) {
          await page.locator(`p[title="${label}"]`).first().click();
          await page.waitForTimeout(150);
          problems.push(
            ...(await report(page, label, vp.name, scheme, "closed")),
          );
          problems.push(...(await scanMenus(page, label, vp.name, scheme)));
          for (const tab of (await tabNames(page)).slice(1)) {
            await openTab(page, tab);
            const where = `${label} / ${tab}`;
            problems.push(
              ...(await report(page, where, vp.name, scheme, "closed")),
            );
            problems.push(...(await scanMenus(page, where, vp.name, scheme)));
          }
        }
        expect(problems, problems.join("\n")).toEqual([]);
      });
    }
  }
});

test("a pop-up menu opens with its top edge level with its button", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page);
  await page.goto("/");
  await page.getByRole("button", { name: "Typing" }).first().click();
  const trigger = page.getByRole("button", { name: "Paste", exact: true });
  await trigger.scrollIntoViewIfNeeded();
  const before = await trigger.boundingBox();
  await trigger.click();
  const menu = page.locator("div.fixed.overflow-y-auto").first();
  await expect(menu).toBeVisible();
  const open = await menu.boundingBox();
  expect(before).not.toBeNull();
  expect(open).not.toBeNull();
  expect(Math.abs(open!.y - before!.y)).toBeLessThanOrEqual(1);
});

/** Runs in the page: push buttons wider than their label, pop-ups that clip it. */
function scanControls(): string[] {
  const out: string[] = [];
  const shown = (el: Element) => {
    const r = el.getBoundingClientRect();
    return r.width > 0 && r.height > 0;
  };
  for (const b of Array.from(document.querySelectorAll("[data-push]"))) {
    if (!shown(b)) continue;
    const range = document.createRange();
    range.selectNodeContents(b);
    const label = range.getBoundingClientRect().width;
    const w = b.getBoundingClientRect().width;
    // Label plus 12px each side, 2px tolerance; the 72px minimum otherwise.
    // A button widened to line up with the others in its group is checked by
    // alignment.spec.ts instead.
    if (
      !b.hasAttribute("data-shared-width") &&
      w > Math.max(72, label + 24 + 2)
    ) {
      out.push(
        `push button ${JSON.stringify(b.textContent)} is ${w}px for a ${label}px label`,
      );
    }
    if (Math.abs(b.getBoundingClientRect().height - 24) > 0.5) {
      out.push(`push button ${JSON.stringify(b.textContent)} is not 24px tall`);
    }
  }
  for (const b of Array.from(
    document.querySelectorAll("button[aria-expanded]"),
  )) {
    // The sidebar's model status button (aria-haspopup) shortens long model
    // names on purpose and shows the full name in its title.
    if (
      !shown(b) ||
      b.hasAttribute("aria-haspopup") ||
      !b.querySelector('svg path[d^="M8 9.5l4-4"]')
    )
      continue;
    const span = b.querySelector("span");
    if (span && span.scrollWidth > span.clientWidth + 0.5) {
      out.push(
        `pop-up ${JSON.stringify(b.textContent)} clips its label (${span.scrollWidth} in ${span.clientWidth})`,
      );
    }
    const w = b.getBoundingClientRect().width;
    if (w < 96 - 0.5 || w > 260 + 0.5) {
      out.push(`pop-up ${JSON.stringify(b.textContent)} is ${w}px wide`);
    }
  }
  return out;
}

test("push buttons hug their label and pop-ups never clip theirs, on every page", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1100, height: 900 });
  await installModelApp(page);
  await page.goto("/");
  await page.locator("p[title]").first().waitFor();
  const labels = await page
    .locator("p[title]")
    .evaluateAll((els) => els.map((e) => e.getAttribute("title") ?? ""));
  const problems: string[] = [];
  for (const label of labels.filter(Boolean)) {
    await page.locator(`p[title="${label}"]`).first().click();
    await page.waitForTimeout(250);
    for (const p of await page.evaluate(scanControls)) {
      problems.push(`${label}: ${p}`);
    }
    for (const tab of (await tabNames(page)).slice(1)) {
      await openTab(page, tab);
      for (const p of await page.evaluate(scanControls)) {
        problems.push(`${label} / ${tab}: ${p}`);
      }
    }
  }
  expect(problems, problems.join("\n")).toEqual([]);
});

test("a pop-up is as wide as its longest option, whichever is chosen", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1100, height: 900 });
  await installModelApp(page);
  await page.goto("/");
  await page.locator('p[title="General"]').first().click();
  const trigger = page.getByRole("button", {
    name: "Keep Running in the Menu Bar",
  });
  await expect(trigger).toBeVisible();
  const width = (await trigger.boundingBox())!.width;
  await trigger.click();
  const widest = await page
    .locator("div.fixed.overflow-y-auto button span.block")
    .evaluateAll((els) =>
      Math.max(
        ...els.map((el) => {
          const r = document.createRange();
          r.selectNodeContents(el);
          return r.getBoundingClientRect().width;
        }),
      ),
    );
  // The shortest choice is selected here, the longest is not; the button
  // still has room for the longest plus its padding and chevron.
  expect(width).toBeGreaterThanOrEqual(widest + 32);
  expect(width).toBeLessThanOrEqual(260);
});

test("a menu opened from a button half under the window's bottom bar stays open", async ({
  page,
}) => {
  // Clicking focuses the button, the pane scrolls to show all of it, and that
  // scroll used to close the menu the moment it opened.
  await installModelApp(page, {
    settings: {
      custom_words: Array.from({ length: 14 }, (_, i) => `word${i}`),
      dictionary_folders: [
        { name: "One", words: [], collapsed: true },
        { name: "Two", words: [], collapsed: true },
      ],
    },
  });
  await page.setViewportSize({ width: 880, height: 680 });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').first().click();
  for (const [label, menu] of [
    ["Choose an icon for Two", '[role="dialog"]'],
    ["Set default priority for Two", "div.fixed.overflow-y-auto"],
  ]) {
    const button = page.getByRole("button", { name: label });
    await expect(button).toBeAttached();
    await page.evaluate((name) => {
      const b = document.querySelector(`[aria-label="${name}"]`)!;
      let pane = b.parentElement;
      while (
        pane &&
        !(
          pane.scrollHeight > pane.clientHeight + 4 &&
          /auto|scroll/.test(getComputedStyle(pane).overflowY)
        )
      )
        pane = pane.parentElement;
      pane!.scrollTop += b.getBoundingClientRect().bottom - (innerHeight - 20);
    }, label);
    await page.waitForTimeout(300);
    await button.click();
    await page.waitForTimeout(300);
    await expect(page.locator(menu)).toHaveCount(1);
    await page.keyboard.press("Escape");
    await expect(page.locator(menu)).toHaveCount(0);
  }
});
