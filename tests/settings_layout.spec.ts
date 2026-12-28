import { test, expect, type Page } from "./test";
import { DEFAULT_SETTINGS, installTauriMock, tauriCalls } from "./tauriMock";

const sidebarItem = (page: Page, label: string) =>
  page.locator(`p[title="${label}"]`);

/** Rows by their title, exactly; a row's explanation lives in its info button. */
const rows = (page: Page, label: string) =>
  page.locator("div.group\\/row", {
    has: page.getByRole("heading", {
      name: label,
      exact: true,
      includeHidden: true,
    }),
  });

const row = (page: Page, label: string) =>
  page.locator("div.group\\/row", { hasText: label }).first();

/** Start the app with the given values as the user's, and the stock ones as defaults. */
const start = async (page: Page, changed: Record<string, unknown> = {}) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, {
    commands: {
      get_app_settings: { ...DEFAULT_SETTINGS, ...changed },
      get_default_settings: { ...DEFAULT_SETTINGS },
    },
  });
  await page.goto("/");
};

const open = async (page: Page, label: string) => {
  await sidebarItem(page, label).click();
  await expect(
    page.getByRole("heading", { name: label, exact: true, level: 1 }),
  ).toBeVisible();
};

test.describe("sidebar", () => {
  test("lists the pages in order with a divider between the groups", async ({
    page,
  }) => {
    await start(page);
    await sidebarItem(page, "About").waitFor();
    const names = await page
      .locator("nav.sidebar > button:not([aria-label])")
      .allInnerTexts();
    expect(names.map((n) => n.trim())).toEqual([
      "History",
      "Transcribe Files",
      "General",
      "Recording",
      "Models",
      "Dictionary",
      "Proofreading",
      "Typing",
      "Appearance",
      "Beta",
      "About",
    ]);
    // Tools | Settings | System: two hairlines, none at the ends.
    await expect(page.getByTestId("sidebar-divider")).toHaveCount(2);
    const kids = await page
      .locator("nav.sidebar > *")
      .evaluateAll((els) =>
        els.map((e) =>
          e.getAttribute("data-testid") === "sidebar-divider"
            ? "|"
            : (e.textContent ?? "").trim(),
        ),
      );
    const flat = kids.join(",");
    expect(flat).toContain("Transcribe Files,|,General");
    expect(flat).toContain("Beta,|,About");
    const rect = await page
      .getByTestId("sidebar-divider")
      .first()
      .boundingBox();
    expect(rect?.height).toBe(1);
  });

  test("Debug sits in the last group when debug mode is on", async ({
    page,
  }) => {
    await start(page, { debug_mode: true });
    await sidebarItem(page, "About").waitFor();
    const kids = await page
      .locator("nav.sidebar > button:not([aria-label])")
      .allInnerTexts();
    expect(kids.slice(-2).map((n) => n.trim())).toEqual(["Debug", "About"]);
    await expect(page.getByTestId("sidebar-divider")).toHaveCount(2);
  });
});

test.describe("rows live on their new pages", () => {
  const MOVES: { label: string; page: string; gone: string[] }[] = [
    { label: "Input", page: "Recording", gone: ["General", "Debug"] },
    { label: "Instant start", page: "Recording", gone: ["Debug"] },
    { label: "Skip silence", page: "Recording", gone: ["Beta"] },
    { label: "Hold Threshold", page: "General", gone: ["Debug"] },
    { label: "Paste Delay (Before)", page: "Typing", gone: ["Debug"] },
    { label: "Keep the Model Loaded", page: "Models", gone: ["Beta"] },
    { label: "Remove filler words", page: "Dictionary", gone: ["Typing"] },
    { label: "Remove Restarts", page: "Dictionary", gone: ["Typing"] },
    {
      label: "Word Correction Threshold",
      page: "Dictionary",
      gone: ["Debug"],
    },
    { label: "Confirmation Card", page: "Appearance", gone: ["Dictionary"] },
    { label: "Theme", page: "Appearance", gone: ["General"] },
    { label: "Show in menu bar", page: "Appearance", gone: ["General"] },
    { label: "How Text Is Entered", page: "Typing", gone: ["Beta"] },
  ];

  for (const move of MOVES) {
    test(`${move.label} is on ${move.page}`, async ({ page }) => {
      await start(page, { debug_mode: true });
      await open(page, move.page);
      await expect(rows(page, move.label)).toHaveCount(1);
      for (const old of move.gone) {
        await open(page, old);
        await expect(rows(page, move.label)).toHaveCount(0);
      }
    });
  }

  test("Beta explains itself behind the info button by its title", async ({
    page,
  }) => {
    await start(page);
    await open(page, "Beta");
    const intro = "These are experiments. They may change or go away.";
    await expect(page.getByText(intro)).toHaveCount(0);
    await page
      .getByRole("button", { name: "More information" })
      .first()
      .click();
    await expect(page.getByRole("tooltip")).toContainText(intro);
    await expect(
      page.getByText("Limit detection to spoken languages").first(),
    ).toBeVisible();
  });

  test("Debug keeps only its own rows", async ({ page }) => {
    await start(page, { debug_mode: true });
    await open(page, "Debug");
    await expect(page.getByText("Hold Threshold")).toHaveCount(0);
    await expect(page.getByText("Paste Delay (Before)")).toHaveCount(0);
    await expect(page.getByText("Extra Recording Buffer")).toHaveCount(0);
  });
});

test.describe("Every option shows", () => {
  test("no page hides options behind a disclosure", async ({ page }) => {
    await start(page);
    for (const label of ["General", "Recording", "Typing", "Models"]) {
      await open(page, label);
      await expect(
        page.getByRole("button", { name: "More Options" }),
      ).toHaveCount(0);
      await expect(
        page.locator("button[aria-expanded][aria-controls]"),
      ).toHaveCount(0);
    }
    await open(page, "Typing");
    await expect(page.getByText("Paste Delay (Before)")).toBeVisible();
  });
});

test.describe("row reset", () => {
  const reset = (page: Page, label: string) =>
    row(page, label).getByRole("button", { name: /^Reset .+ to default$/ });

  test("shows only for a changed row and restores the default", async ({
    page,
  }) => {
    await start(page, { theme: "dark" });
    await open(page, "Appearance");
    await expect(reset(page, "Theme")).toBeVisible();
    await expect(reset(page, "Show in menu bar")).toHaveCount(0);
    await expect(reset(page, "Theme")).toHaveAttribute(
      "title",
      "Reset to Default",
    );
    await reset(page, "Theme").click();
    await expect(reset(page, "Theme")).toHaveCount(0);
    await expect
      .poll(async () =>
        (await tauriCalls(page)).some((c) => c.cmd === "change_theme_setting"),
      )
      .toBe(true);
  });

  test("does not move the control", async ({ page }) => {
    await start(page, { theme: "dark" });
    await open(page, "Appearance");
    const control = row(page, "Theme").locator("button[aria-expanded]");
    const before = await control.boundingBox();
    await reset(page, "Theme").click();
    const after = await control.boundingBox();
    expect(after?.x).toBe(before?.x);
    expect(after?.width).toBe(before?.width);
  });
});

test.describe("Restore Defaults", () => {
  const restore = (page: Page) =>
    page.getByRole("button", { name: "Restore Defaults…" });

  test("is disabled when nothing differs", async ({ page }) => {
    await start(page);
    await open(page, "Appearance");
    await expect(restore(page)).toBeDisabled();
  });

  test("lists changed rows and restores them on confirm", async ({ page }) => {
    await start(page, { theme: "dark", show_tray_icon: false });
    await open(page, "Appearance");
    await expect(restore(page)).toBeEnabled();
    await restore(page).click();
    const dialog = page.getByRole("dialog", { name: "Restore Defaults?" });
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText("Theme", { exact: true })).toBeVisible();
    await expect(dialog.getByText("Show in menu bar")).toBeVisible();
    await expect(dialog.getByText("App Icon Color")).toHaveCount(0);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(restore(page)).toBeEnabled();
    await restore(page).click();
    await dialog.getByRole("button", { name: "Restore Defaults" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(restore(page)).toBeDisabled();
  });

  test("counts rows changed lower on the page", async ({ page }) => {
    await start(page, { paste_delay_ms: 200 });
    await open(page, "Typing");
    await expect(restore(page)).toBeEnabled();
  });

  test("leaves dictionary words alone", async ({ page }) => {
    await start(page, {
      custom_words: ["Kubernetes"],
      filler_word_removal_enabled: true,
    });
    await open(page, "Dictionary");
    await restore(page).click();
    const dialog = page.getByRole("dialog", { name: "Restore Defaults?" });
    await expect(dialog.getByText("Remove filler words")).toBeVisible();
    await expect(dialog.getByText("Kubernetes")).toHaveCount(0);
    await dialog.getByRole("button", { name: "Restore Defaults" }).click();
    const sent = (await tauriCalls(page))
      .map((c) => c.cmd)
      .filter((cmd) => /^(add|remove|delete|clear)_/i.test(cmd));
    expect(sent).toEqual([]);
    await expect(page.getByText("Kubernetes").first()).toBeVisible();
  });

  test("is not on History, Transcribe Files or About", async ({ page }) => {
    await start(page);
    for (const label of ["History", "Transcribe Files", "About"]) {
      await sidebarItem(page, label).click();
      await expect(restore(page)).toHaveCount(0);
    }
  });
});

test.describe("Dictionary Numbers and Punctuation reset", () => {
  const numbersChanged = {
    number_format: {
      ...DEFAULT_SETTINGS.number_format,
      style: "plain",
      rules: [{ said: "x", typed: "y" }],
    },
  };
  const savedFormats = async (page: Page) =>
    (await tauriCalls(page))
      .filter((c) => c.cmd === "change_number_format_setting")
      .map((c) => (c.args as { format: Record<string, unknown> }).format);
  const restore = (page: Page) =>
    page.getByRole("button", { name: "Restore Defaults…" });

  test("Number Style row resets one field and keeps the rules", async ({
    page,
  }) => {
    await start(page, numbersChanged);
    await open(page, "Dictionary");
    await page.getByRole("tab", { name: "Numbers" }).click();
    const reset = row(page, "Number Style").getByRole("button", {
      name: /^Reset .+ to default$/,
    });
    await expect(reset).toBeVisible();
    await reset.click();
    await expect(reset).toHaveCount(0);
    const last = (await savedFormats(page)).at(-1);
    expect(last?.style).toBe("language");
    expect(last?.rules).toEqual([{ said: "x", typed: "y" }]);
  });

  test("Restore Defaults on Numbers lists changed rows and keeps rules", async ({
    page,
  }) => {
    await start(page, numbersChanged);
    await open(page, "Dictionary");
    await page.getByRole("tab", { name: "Numbers" }).click();
    await expect(restore(page)).toBeEnabled();
    await restore(page).click();
    const dialog = page.getByRole("dialog", { name: "Restore Defaults?" });
    await expect(dialog.getByText("Number Style")).toBeVisible();
    await expect(dialog.getByText("Spell Out Up To")).toHaveCount(0);
    await dialog.getByRole("button", { name: "Restore Defaults" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(restore(page)).toBeDisabled();
    const saves = await savedFormats(page);
    expect(saves).toHaveLength(1);
    expect(saves[0].style).toBe("language");
    expect(saves[0].rules).toEqual([{ said: "x", typed: "y" }]);
  });

  test("Punctuation tab resets Say punctuation", async ({ page }) => {
    await start(page, { spoken_punctuation: false });
    await open(page, "Dictionary");
    await page.getByRole("tab", { name: "Punctuation" }).click();
    await expect(
      row(page, "Say punctuation").getByRole("button", {
        name: /^Reset .+ to default$/,
      }),
    ).toBeVisible();
    await expect(restore(page)).toBeEnabled();
    await restore(page).click();
    const dialog = page.getByRole("dialog", { name: "Restore Defaults?" });
    await dialog.getByRole("button", { name: "Restore Defaults" }).click();
    await expect(dialog).toHaveCount(0);
    const calls = (await tauriCalls(page)).filter(
      (c) => c.cmd === "change_spoken_punctuation_setting",
    );
    expect(calls.at(-1)?.args).toEqual({ enabled: true });
    await expect(restore(page)).toBeDisabled();
  });
});

/**
 * Where a page's content starts: its sections, whether each is titled, and
 * where the first title and the first card sit.
 */
const pageStructure = (page: Page) =>
  page.evaluate(() => {
    const root = [...document.querySelectorAll(".settings-page")].find((el) =>
      el.querySelector("section"),
    );
    const sections = [...(root?.querySelectorAll("section") ?? [])];
    const untitled = sections
      .filter((s) => {
        const first = s.firstElementChild;
        return !(first?.tagName === "H2" || first?.querySelector("h2"));
      })
      .map((s) => (s.textContent ?? "").slice(0, 40));
    const first = sections[0];
    const box = (el: Element | null | undefined) => {
      const r = el?.getBoundingClientRect();
      return r ? `${Math.round(r.left)},${Math.round(r.top)}` : "none";
    };
    return {
      untitled,
      heading: box(first?.querySelector("h2")),
      card: box(first?.querySelector(".bg-group")),
    };
  });

test.describe("Page structure", () => {
  // Every page reads page title, then titled sections. A page that opened on
  // an untitled card started 28px higher than its neighbours, so switching
  // pages made the content jump.
  const SAME_START = [
    "General",
    "Recording",
    "Models",
    "Dictionary",
    "Proofreading",
    "Typing",
    "Appearance",
    "Beta",
  ];

  test("every page's first section starts at the same place", async ({
    page,
  }) => {
    await start(page, { post_process_enabled: true });
    const starts: Record<string, string> = {};
    for (const label of SAME_START) {
      await open(page, label);
      const { heading, card } = await pageStructure(page);
      starts[label] = `title ${heading} card ${card}`;
    }
    const expected = starts[SAME_START[0]];
    expect(starts).toEqual(
      Object.fromEntries(SAME_START.map((label) => [label, expected])),
    );
  });

  test("every section on every page has a title", async ({ page }) => {
    await start(page, { post_process_enabled: true, debug_mode: true });
    const untitled: Record<string, string[]> = {};
    for (const label of [...SAME_START, "About", "Debug"]) {
      await open(page, label);
      const found = (await pageStructure(page)).untitled;
      if (found.length) untitled[label] = found;
    }
    expect(untitled).toEqual({});
  });
});

test("restoring an unsupported system language reads in English", async ({
  page,
}) => {
  await installTauriMock(page, {
    commands: {
      get_app_settings: { ...DEFAULT_SETTINGS, app_language: "de" },
      get_default_settings: { ...DEFAULT_SETTINGS, app_language: "fi" },
    },
  });
  await page.goto("/");
  await page.locator('p[title="Allgemein"]').click();
  await page
    .getByRole("button", { name: "Standardwerte wiederherstellen…" })
    .click();
  await page
    .getByRole("dialog")
    .getByRole("button")
    .filter({ hasText: "wiederherstellen" })
    .click();
  await expect(page.locator('p[title="General"]')).toBeVisible();
});
