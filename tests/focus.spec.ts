import { test, expect, type Page } from "@playwright/test";
import { installModelApp } from "./modelFixtures";

// Tabbing through a page must always show where focus is. A control that
// suppresses the browser's ring on :focus and draws its own on :focus-visible
// can silently draw nothing (Tailwind's outline-hidden also zeroes the style
// the ring reads), so every Tab stop is checked for a visible outline or ring.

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

/** How many Tab presses to sample per page. */
const STOPS = 40;

const open = async (page: Page, theme: "light" | "dark") => {
  await installModelApp(page, {
    settings: {
      theme,
      post_process_enabled: true,
      debug_mode: true,
      dictionary_folders: [
        { name: "Work", words: ["Kubernetes"], collapsed: false },
      ],
      custom_words: ["Kubernetes"],
    },
  });
  await page.setViewportSize({ width: 880, height: 680 });
  await page.goto("/");
};

/** The focused element's name if it shows no focus indicator, else null. */
const unmarked = (page: Page) =>
  page.evaluate(() => {
    const el = document.activeElement as HTMLElement | null;
    if (!el || el === document.body || !el.matches(":focus-visible")) {
      return null;
    }
    const r = el.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) return null;
    const s = getComputedStyle(el);
    const outline = s.outlineStyle !== "none" && parseFloat(s.outlineWidth) > 0;
    const ring = s.boxShadow !== "none";
    if (outline || ring) return null;
    return (
      el.getAttribute("aria-label") ||
      el.textContent?.trim().slice(0, 40) ||
      el.tagName
    );
  });

test.describe("keyboard focus is always visible", () => {
  for (const scheme of ["light", "dark"] as const)
    for (const label of PAGES) {
      test(`${label}, ${scheme}: every Tab stop draws a ring`, async ({
        page,
      }) => {
        await page.emulateMedia({ colorScheme: scheme });
        await open(page, scheme);
        await page
          .getByRole("button", { name: label, exact: true })
          .first()
          .click();
        await page.evaluate(() => document.fonts.ready);
        const missing = new Set<string>();
        for (let i = 0; i < STOPS; i++) {
          await page.keyboard.press("Tab");
          const name = await unmarked(page);
          if (name) missing.add(name);
        }
        expect([...missing]).toEqual([]);
      });
    }
});
