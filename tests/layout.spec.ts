import { test, expect, type Page } from "./test";
import { installTauriMock } from "./tauriMock";
import { installModelApp } from "./modelFixtures";

/**
 * Layout checks over rendered geometry, as general rules rather than one per
 * screen:
 * - repeated rows line their text up in columns;
 * - no text is clipped, overlaps its siblings or runs off its container;
 * - every icon shares a vertical center with a neighbor on its line (a field,
 *   a button, another icon or the text beside it);
 * - no button or icon covers text it doesn't hold;
 * - a settings row explains itself only behind its info button, never in a
 *   caption under the title;
 * - nothing outside a pop-up draws a drop shadow;
 * - a More Options disclosure holds at least two rows.
 * Every sidebar section and tab runs at two widths in both color schemes with
 * every row changed, so each Reset button shows, and every Dropdown plus the
 * language picker is opened and checked too.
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
  kind:
    | "column"
    | "clipped"
    | "overlap"
    | "offscreen"
    | "off-center"
    | "covers-text"
    | "caption"
    | "drop-shadow"
    | "lone-option";
  where: string;
  detail: string;
}

/** Runs in the page. Measures rendered text geometry and returns findings. */
/**
 * Scans the page, or with `inside` (a selector such as '[role="dialog"]') the
 * open pop-up it names, which is then measured as the page and everything
 * outside it is skipped.
 */
function scanLayout(inside?: string): Finding[] {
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
        // A column whose text is centered is aligned on its midpoint.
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

  // Pop-ups (menus, tooltips, dialogs) float over the page on their own layer.
  const root = inside ? document.querySelector(inside) : null;
  const floating = (el: Element) => {
    if (root && !root.contains(el)) return true;
    for (let c: Element | null = el; c && c !== root; c = c.parentElement) {
      const cs = getComputedStyle(c);
      if (cs.position === "fixed") return true;
      if (cs.position === "absolute" && cs.zIndex !== "auto") return true;
      if (/^(menu|listbox|dialog|tooltip)$/.test(c.getAttribute("role") ?? ""))
        return true;
    }
    return false;
  };
  const center = (r: DOMRect) => r.top + r.height / 2;
  const short = (el: Element) =>
    (
      el.getAttribute("aria-label") ??
      el.closest("[aria-label]")?.getAttribute("aria-label") ??
      el.textContent ??
      ""
    )
      .trim()
      .slice(0, 30);

  /** Each rendered line of every visible text node, with its element. */
  const lines: { el: Element; rect: DOMRect }[] = [];
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const el = n.parentElement;
    if (!el || !n.textContent?.trim() || !visible(el)) continue;
    if (el.closest("script, style, title, option")) continue;
    const range = document.createRange();
    range.selectNodeContents(n);
    for (const r of Array.from(range.getClientRects()))
      if (r.width > 1 && r.height > 1) lines.push({ el, rect: r });
  }

  // 5. Icons centered on their line. An icon passes when its vertical center
  // matches a neighbor beside it: the nearest field, button, icon or text
  // line on its left or right that shares its height band.
  const CONTROL =
    "input, select, textarea, button, [role=switch], [role=checkbox], [role=slider], [role=button]";
  const iconOnly = (b: Element) =>
    !(b.textContent ?? "").trim() && b.querySelector("svg, img");
  const icons = Array.from(
    document.querySelectorAll<SVGSVGElement>("body svg"),
  ).filter((svg) => {
    if (!visible(svg) || floating(svg)) return false;
    if (svg.parentElement?.closest("svg")) return false;
    const r = svg.getBoundingClientRect();
    if (r.width < 8 || r.height < 8 || r.height > 40) return false;
    // An icon inside a labeled button is part of that button's line.
    const host = svg.closest(CONTROL);
    return !host || iconOnly(host);
  });
  const boxes: { el: Element; rect: DOMRect }[] = [
    ...Array.from(document.querySelectorAll(CONTROL))
      .filter((e) => visible(e) && !floating(e))
      .map((e) => ({ el: e, rect: e.getBoundingClientRect() })),
    ...icons.map((e) => ({
      el: e as Element,
      rect: e.getBoundingClientRect(),
    })),
    ...lines.filter((l) => !floating(l.el)),
  ];
  for (const svg of icons) {
    const host = svg.closest(CONTROL) ?? svg;
    const r = svg.getBoundingClientRect();
    const near = (side: "left" | "right") => {
      let best: { el: Element; rect: DOMRect; gap: number } | null = null;
      for (const b of boxes) {
        if (b.el === host || host.contains(b.el) || b.el.contains(host))
          continue;
        const gap =
          side === "left" ? r.left - b.rect.right : b.rect.left - r.right;
        if (gap < -0.5 || gap > 24) continue;
        const band =
          Math.min(r.bottom, b.rect.bottom) - Math.max(r.top, b.rect.top);
        if (band < Math.min(r.height, b.rect.height) * 0.5) continue;
        if (!best || gap < best.gap) best = { ...b, gap };
      }
      return best;
    };
    const neighbors = [near("left"), near("right")].filter(
      (n): n is { el: Element; rect: DOMRect; gap: number } => n !== null,
    );
    if (!neighbors.length) continue;
    const offsets = neighbors.map((n) => center(r) - center(n.rect));
    if (offsets.some((o) => Math.abs(o) <= 1.5)) continue;
    findings.push({
      kind: "off-center",
      where: label(host),
      detail: `icon "${short(host)}" is ${offsets
        .map((o, k) => `${o.toFixed(1)}px off "${short(neighbors[k].el)}"`)
        .join(" and ")}`,
    });
  }

  // 6. A button or icon never covers text it doesn't hold.
  // What shows of a box once every ancestor that clips or scrolls has cut it:
  // text scrolled under a pinned footer is out of sight, not covered.
  const shown = (el: Element, r: DOMRect) => {
    let { left, right, top, bottom } = r;
    for (let p = el.parentElement; p; p = p.parentElement) {
      const s = getComputedStyle(p);
      if (s.overflowX === "visible" && s.overflowY === "visible") continue;
      const b = p.getBoundingClientRect();
      left = Math.max(left, b.left);
      right = Math.min(right, b.right);
      top = Math.max(top, b.top);
      bottom = Math.min(bottom, b.bottom);
    }
    return { left, right, top, bottom };
  };
  const covering = [
    ...Array.from(document.querySelectorAll(CONTROL)),
    ...icons,
  ].filter((e) => visible(e) && !floating(e));
  for (const c of covering) {
    const r = shown(c, c.getBoundingClientRect());
    for (const l of lines) {
      if (c.contains(l.el) || l.el.contains(c) || floating(l.el)) continue;
      const t = shown(l.el, l.rect);
      const ox = Math.min(r.right, t.right) - Math.max(r.left, t.left);
      const oy = Math.min(r.bottom, t.bottom) - Math.max(r.top, t.top);
      if (ox > 1 && oy > 1)
        findings.push({
          kind: "covers-text",
          where: label(c),
          detail: `"${short(c)}" covers "${l.el.textContent?.trim().slice(0, 24)}" by ${ox.toFixed(1)}x${oy.toFixed(1)}px`,
        });
    }
  }

  // 7. A settings row's explanation lives behind its info button: the title
  // column holds the title and at most a live status line.
  for (const row of Array.from(
    document.querySelectorAll('[class~="group/row"]'),
  )) {
    if (!visible(row)) continue;
    // The title column is the row's child that holds its title.
    let titleCol: Element | null = row.querySelector("h3");
    while (titleCol && titleCol.parentElement !== row)
      titleCol = titleCol.parentElement;
    if (!titleCol) continue;
    for (const l of lines) {
      if (!titleCol.contains(l.el)) continue;
      if (l.el.closest("h3, [role=status], [role=alert], button, label"))
        continue;
      if (l.el.closest(CONTROL)) continue;
      findings.push({
        kind: "caption",
        where: label(row),
        detail: `"${row.querySelector("h3")?.textContent?.trim().slice(0, 24)}" explains itself under its title ("${l.el.textContent?.trim().slice(0, 30)}"); put it in the info button`,
      });
      break;
    }
  }

  // 8. Flat controls: only a pop-up may cast a shadow below itself.
  for (const el of Array.from(document.querySelectorAll("body *"))) {
    // The dialog being scanned is itself a pop-up.
    if (el === root || !visible(el) || floating(el)) continue;
    const shadow = getComputedStyle(el).boxShadow;
    if (!shadow || shadow === "none") continue;
    for (const part of shadow.split(/,(?![^(]*\))/)) {
      if (/inset/.test(part)) continue;
      const px = (
        part.replace(/rgba?\([^)]*\)|#[0-9a-f]+/gi, "").match(/-?[\d.]+px/g) ??
        []
      ).map(parseFloat);
      const [, y = 0, blur = 0] = px;
      // A faint hairline (the grouped-list edge) is a border, not a shadow.
      const alpha = Number(part.match(/rgba\([^)]*,\s*([\d.]+)\)/)?.[1] ?? 1);
      if (alpha >= 0.08 && y >= 1 && blur <= y * 2)
        findings.push({
          kind: "drop-shadow",
          where: label(el),
          detail: `"${short(el)}" draws a drop shadow (${part.trim()})`,
        });
    }
  }

  // 9. A More Options disclosure is worth its click only over two rows or more.
  for (const b of Array.from(
    document.querySelectorAll("button[aria-controls][aria-expanded]"),
  )) {
    if (!visible(b) || !/^More Options$/.test(b.textContent?.trim() ?? ""))
      continue;
    const panel = document.getElementById(b.getAttribute("aria-controls")!);
    const rows = panel?.querySelectorAll('[class~="group/row"]').length ?? 0;
    if (rows < 2)
      findings.push({
        kind: "lone-option",
        where: label(b),
        detail: `More Options hides ${rows} row; show it instead`,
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
  await installTauriMock(page, { settings: SETTINGS, everyRowChanged: true });
  await page.goto("/");
  await page.locator("p[title]").first().waitFor();
}

async function report(
  page: Page,
  section: string,
  vp: string,
  scheme: string,
  state: string,
  inside?: string,
): Promise<string[]> {
  const found = await page.evaluate(scanLayout, inside);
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

/**
 * Dialogs float over the page, so the section sweep skips them. Each one here
 * is opened in its fullest state and scanned as if it were the page.
 */
const DIALOGS: {
  name: string;
  section: string;
  tab?: string;
  open: (page: Page) => Promise<void>;
}[] = [
  {
    name: "edit pattern",
    section: "Dictionary",
    tab: "Patterns",
    open: async (page) => {
      await page.getByRole("button", { name: "Edit Email Address" }).click();
      const dialog = page.getByRole("dialog");
      // A part listing its words as chips, a mention chip, and a try-it result.
      await dialog.getByRole("button", { name: "A Name" }).click();
      await page
        .locator("div.fixed.z-\\[60\\] > button")
        .filter({ hasText: "One of These Words" })
        .click();
      for (const [field, word] of [
        ["Words for name", "fern"],
        ["Only When I Mention", "email"],
      ]) {
        const input = dialog.getByRole("textbox", { name: field });
        await input.fill(word);
        await input.press("Enter");
      }
      await dialog
        .getByPlaceholder("my email is fern dot quill at inkwell dot io")
        .fill("my email is fern at inkwell dot io");
    },
  },
  {
    name: "new pattern with a taken name",
    section: "Dictionary",
    tab: "Patterns",
    open: async (page) => {
      await page.getByRole("button", { name: "Add Pattern" }).click();
      await page
        .getByRole("dialog")
        .getByPlaceholder("Email Address")
        .fill("Email Address");
    },
  },
  {
    name: "add spoken punctuation",
    section: "Dictionary",
    tab: "Punctuation",
    open: async (page) => {
      await page.getByRole("button", { name: "Add Your Own" }).click();
    },
  },
];

test.describe("dialog layout", () => {
  for (const scheme of SCHEMES) {
    for (const d of DIALOGS) {
      test(`${d.section} / ${d.name}, ${scheme}`, async ({ page }) => {
        await page.emulateMedia({ colorScheme: scheme });
        await open(page, 1280, 800);
        await page.locator(`p[title="${d.section}"]`).first().click();
        if (d.tab) await openTab(page, d.tab);
        await d.open(page);
        await expect(page.getByRole("dialog")).toBeVisible();
        await page.waitForTimeout(250);
        const problems = await report(
          page,
          `${d.section} / ${d.name}`,
          "1280",
          scheme,
          "dialog open",
          '[role="dialog"]',
        );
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

test("each layout rule flags its fault", async ({ page }) => {
  await open(page, 1280, 800);
  const scan = async () =>
    (await page.evaluate(scanLayout)).map((f) => `${f.kind}: ${f.detail}`);

  await page.locator('p[title="General"]').first().click();
  await page.waitForTimeout(150);
  expect(await scan()).toEqual([]);

  // A caption under a title, an icon dropped 3px, a hard drop shadow, and a
  // Reset button pushed onto the next row's title.
  await page.evaluate(() => {
    const rows = Array.from(document.querySelectorAll('[class~="group/row"]'));
    const withReset = rows.find((r) =>
      r.querySelector('button[aria-label^="Reset"]'),
    )!;
    const title = withReset.querySelector("h3")!;
    const caption = document.createElement("p");
    caption.textContent = "Explains the setting under its title";
    title.parentElement!.after(caption);
    const info = rows
      .map((r) => r.querySelector('button[aria-label="More information"]'))
      .find(Boolean) as HTMLElement;
    info.style.transform = "translateY(3px)";
    const target = rows[rows.indexOf(withReset) + 1].querySelector("h3")!;
    const reset = withReset.querySelector(
      'button[aria-label^="Reset"]',
    ) as HTMLElement;
    const a = reset.getBoundingClientRect();
    const b = target.getBoundingClientRect();
    reset.style.transform = `translate(${b.left - a.left}px, ${b.top - a.top}px)`;
    const push = document.querySelector("button") as HTMLElement;
    push.style.boxShadow = "0 2px 0 rgb(0, 0, 0)";
  });
  const kinds = new Set((await scan()).map((f) => f.split(":")[0]));
  expect([...kinds].sort()).toEqual(
    expect.arrayContaining([
      "caption",
      "covers-text",
      "drop-shadow",
      "off-center",
    ]),
  );

  // A More Options disclosure left with one row.
  await page.reload();
  await page.locator('p[title="Typing"]').first().click();
  await page.waitForTimeout(150);
  await page.evaluate(() => {
    const more = Array.from(document.querySelectorAll("button")).find(
      (b) => b.textContent?.trim() === "More Options",
    )!;
    const panel = document.getElementById(more.getAttribute("aria-controls")!)!;
    const rows = panel.querySelectorAll('[class~="group/row"]');
    rows.forEach((r, i) => i > 0 && r.remove());
  });
  expect((await scan()).map((f) => f.split(":")[0])).toContain("lone-option");
});
