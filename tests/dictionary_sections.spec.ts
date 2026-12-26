import { test, expect, type Page } from "./test";
import { installTauriMock, tauriCalls, DEFAULT_SETTINGS } from "./tauriMock";

const open = async (page: Page, settings: Record<string, unknown> = {}) => {
  await installTauriMock(page, { settings });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  await expect(
    page.getByRole("heading", { name: "Dictionary", exact: true }),
  ).toBeVisible();
};

const tab = (page: Page, name: string) =>
  page.getByRole("tab", { name, exact: true });

const openNumbers = async (
  page: Page,
  numberFormat: Record<string, unknown> = {},
) => {
  await open(page, {
    number_format: { ...DEFAULT_SETTINGS.number_format, ...numberFormat },
  });
  await tab(page, "Numbers").click();
};

/** The open pop-up menu is drawn in a portal, as buttons. */
const menuItem = (page: Page, name: string) =>
  page.locator("div.fixed.z-\\[60\\] > button").filter({ hasText: name });

const saved = async (page: Page) =>
  (await tauriCalls(page))
    .filter((c) => c.cmd === "change_number_format_setting")
    .map((c) => (c.args as { format: Record<string, unknown> }).format);

const lastSaved = async (page: Page) => (await saved(page)).at(-1);

const choose = async (page: Page, current: string, next: string) => {
  // A trigger in a settings row is named "Title, value".
  const value = current.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  await page
    .getByRole("button", { name: new RegExp(`(^|, )${value}$`) })
    .click();
  await menuItem(page, next).click();
};

test("each recent correction says why it was made", async ({ page }) => {
  const rows = [
    ["alias", "quill mark", "Quillmark", "Listed as misheard"],
    ["close_match", "quilmarc", "Quillmark", "Sounds like Quillmark"],
    ["spelling", "quillmark", "Quillmark", "Dictionary spelling"],
    ["name", "will", "Will", "Name chosen by context"],
    ["split", "BlueLamp", "Blue Lamp", "Joined words split"],
    ["learned", "quell mark", "Quillmark", "Learned from earlier fixes"],
    [
      "close_match",
      "quilmarks",
      "Quillmark".repeat(5),
      "Sounds like Quillmark",
    ],
  ];
  await installTauriMock(page, {
    commands: {
      get_recent_word_changes: rows.map(([kind, from, to], i) => ({
        kind,
        from,
        to,
        timestamp: Date.now(),
        entry_id: i + 1,
      })),
    },
  });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  for (const [, from, , reason] of rows) {
    const row = page
      .locator("div.row-2")
      .filter({ has: page.getByText(from, { exact: true }) })
      .filter({ hasText: reason });
    await expect(row).toHaveCount(1);
    await expect(row).toContainText(/, today \d/);
  }
  // A very long word is cut short, never the time after it.
  const long = page.getByText(/^Sounds like Quillmark.*…, today/);
  await expect(long).toHaveCount(1);
  expect(await long.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0);
});

test.describe("Dictionary sections", () => {
  test("four equal-width tabs, Words selected and showing Custom Words", async ({
    page,
  }) => {
    await open(page, { custom_words: ["Kubernetes"] });
    const list = page.getByRole("tablist", { name: "Dictionary Sections" });
    await expect(list).toBeVisible();
    const names = ["Words", "Numbers", "Punctuation", "Patterns"];
    const widths: number[] = [];
    for (const name of names) {
      await expect(tab(page, name)).toBeVisible();
      widths.push((await tab(page, name).boundingBox())!.width);
    }
    expect(Math.max(...widths) - Math.min(...widths)).toBeLessThanOrEqual(0.5);
    await expect(tab(page, "Words")).toHaveAttribute("aria-selected", "true");
    await expect(tab(page, "Numbers")).toHaveAttribute(
      "aria-selected",
      "false",
    );
    await expect(
      page.getByRole("heading", { name: "Custom Words" }),
    ).toBeVisible();
    await expect(
      page.getByRole("heading", { name: "Style", exact: true }),
    ).toHaveCount(0);
    await expect(page.getByRole("tabpanel")).toHaveAttribute(
      "aria-labelledby",
      /tab-words$/,
    );
  });

  test("arrow keys, Home and End move between tabs", async ({ page }) => {
    await open(page);
    await tab(page, "Words").focus();
    await page.keyboard.press("ArrowRight");
    await expect(tab(page, "Numbers")).toHaveAttribute("aria-selected", "true");
    await expect(tab(page, "Numbers")).toBeFocused();
    await page.keyboard.press("ArrowRight");
    await expect(tab(page, "Punctuation")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await page.keyboard.press("ArrowLeft");
    await expect(tab(page, "Numbers")).toHaveAttribute("aria-selected", "true");
    await page.keyboard.press("End");
    await expect(tab(page, "Patterns")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await page.keyboard.press("Home");
    await expect(tab(page, "Words")).toHaveAttribute("aria-selected", "true");
    await expect(tab(page, "Numbers")).toHaveAttribute("tabindex", "-1");
  });

  test("Punctuation shows Quote what people say", async ({ page }) => {
    await open(page);
    await tab(page, "Punctuation").click();
    await expect(
      page.getByRole("checkbox", { name: "Quote what people say" }),
    ).toBeVisible();
    await expect(
      page.getByRole("checkbox", { name: "Write Numbers as Digits" }),
    ).toHaveCount(0);
  });

  test("Numbers shows Style and the rest", async ({ page }) => {
    await openNumbers(page);
    for (const name of [
      "Numbers",
      "Style",
      "Write as Digits",
      "Number Rules",
      "Keep as Words",
    ]) {
      await expect(
        page.getByRole("heading", { name, exact: true }),
      ).toBeVisible();
    }
    await expect(
      page.getByRole("checkbox", { name: "Write Numbers as Digits" }),
    ).toBeChecked();
    await expect(
      page.getByText("Times, years and phone numbers are English only"),
    ).toBeVisible();
  });

  test("turning numbers off hides the other groups", async ({ page }) => {
    await openNumbers(page, { enabled: false });
    await expect(
      page.getByRole("heading", { name: "Style", exact: true }),
    ).toHaveCount(0);
    await page
      .getByRole("checkbox", { name: "Write Numbers as Digits" })
      .click({ force: true });
    await expect.poll(() => lastSaved(page)).toMatchObject({ enabled: true });
  });
});

test.describe("Numbers: style", () => {
  test("Spell Out Up To writes spell_out_up_to", async ({ page }) => {
    await openNumbers(page);
    await choose(page, "Nine", "One Hundred");
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ spell_out_up_to: 100 });
    await choose(page, "One Hundred", "Never");
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ spell_out_up_to: 0 });
  });

  test("Number Style writes style", async ({ page }) => {
    await openNumbers(page);
    await choose(page, "Follow Language", "1.234,5");
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ style: "dot_comma" });
    await choose(page, "1.234,5", "1 234,5");
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ style: "space_comma" });
  });

  test("Times writes clock, and Off sets times false", async ({ page }) => {
    await openNumbers(page);
    await choose(page, "3:30 PM", "15:30");
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ times: true, clock: "twenty_four" });
    await choose(page, "15:30", "Off");
    await expect.poll(() => lastSaved(page)).toMatchObject({ times: false });
  });

  test("Phone Numbers writes phone_style, and Off sets phone_numbers false", async ({
    page,
  }) => {
    await openNumbers(page);
    await choose(page, "555-1234", "555.1234");
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ phone_numbers: true, phone_style: "dot" });
    await choose(page, "555.1234", "Off");
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ phone_numbers: false });
  });

  test("Large Numbers writes round_large", async ({ page }) => {
    await openNumbers(page);
    await choose(page, "2 million", "2,000,000");
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ round_large: false });
  });

  test("a digit switch writes its field", async ({ page }) => {
    await openNumbers(page);
    await page
      .getByRole("checkbox", { name: "Ordinals" })
      .click({ force: true });
    await expect.poll(() => lastSaved(page)).toMatchObject({ ordinals: false });
  });

  test("a saved format from before these options still renders", async ({
    page,
  }) => {
    await open(page, {
      number_format: {
        enabled: true,
        small_as_words: true,
        ordinals: true,
        money: true,
        percent: true,
        times: true,
        years: true,
        phone_numbers: true,
        thousands_separator: true,
        round_large: true,
      },
    });
    await tab(page, "Numbers").click();
    await expect(
      page.getByRole("button", { name: /, Follow Language$/ }),
    ).toBeVisible();
    await expect(page.getByRole("button", { name: /, Nine$/ })).toBeVisible();
    await expect(page.getByText("nine to five")).toBeVisible();
  });
});

test.describe("Numbers: your rules", () => {
  const dialogAdd = (page: Page) =>
    page.getByRole("dialog").getByRole("button", { name: "Add", exact: true });

  test("adding a rule saves said and typed", async ({ page }) => {
    await openNumbers(page);
    await expect(page.getByRole("button", { name: "Add Rule" })).toBeVisible();
    await page.getByRole("button", { name: "Add Rule" }).click();
    await expect(dialogAdd(page)).toBeDisabled();
    await page.getByPlaceholder("nine one one").fill("nine one one");
    await expect(dialogAdd(page)).toBeDisabled();
    await page.getByPlaceholder("911").fill("911");
    await dialogAdd(page).click();
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ rules: [{ said: "nine one one", typed: "911" }] });
  });

  test("a duplicate rule is rejected", async ({ page }) => {
    await openNumbers(page, {
      rules: [{ said: "nine one one", typed: "911" }],
    });
    await expect(page.getByText("nine one one", { exact: true })).toBeVisible();
    await page.getByRole("button", { name: "Add Rule" }).click();
    await page.getByPlaceholder("nine one one").fill("  Nine One One ");
    await page.getByPlaceholder("911").fill("112");
    await expect(dialogAdd(page)).toBeDisabled();
  });

  test("Remove drops a rule", async ({ page }) => {
    await openNumbers(page, {
      rules: [
        { said: "nine one one", typed: "911" },
        { said: "four twenty", typed: "420" },
      ],
    });
    await page
      .getByText("nine one one", { exact: true })
      .locator("xpath=ancestor::div[@data-row-size][1]")
      .getByRole("button", { name: "Remove" })
      .click();
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ rules: [{ said: "four twenty", typed: "420" }] });
  });
});

test.describe("Numbers: keep as words", () => {
  const row = (page: Page, phrase: string) =>
    page
      .getByText(phrase, { exact: true })
      .locator("xpath=ancestor::div[@data-row-size][1]");

  test("lists the built-in phrases and removing one adds it to removed_phrases", async ({
    page,
  }) => {
    await openNumbers(page);
    await expect(page.getByText("nine to five", { exact: true })).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Restore Built-In Phrases" }),
    ).toHaveCount(0);
    await row(page, "nine to five")
      .getByRole("button", { name: "Remove" })
      .click();
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ removed_phrases: ["nine to five"] });
    await expect(page.getByText("nine to five", { exact: true })).toHaveCount(
      0,
    );
    await page
      .getByRole("button", { name: "Restore Built-In Phrases" })
      .click();
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ removed_phrases: [] });
    await expect(page.getByText("nine to five", { exact: true })).toBeVisible();
  });

  test("adding a phrase saves keep_as_words, and a listed phrase is refused", async ({
    page,
  }) => {
    await openNumbers(page);
    await page.getByRole("button", { name: "Add Phrase", exact: true }).click();
    const field = page.getByPlaceholder("catch twenty two");
    await field.fill("Catch Twenty Two");
    await expect(
      page
        .getByRole("dialog")
        .getByRole("button", { name: "Add", exact: true }),
    ).toBeDisabled();
    await field.fill("seven eleven");
    await page
      .getByRole("dialog")
      .getByRole("button", { name: "Add", exact: true })
      .click();
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ keep_as_words: ["seven eleven"] });
  });

  test("your own phrase is removed from keep_as_words, not added to removed_phrases", async ({
    page,
  }) => {
    await openNumbers(page, { keep_as_words: ["seven eleven"] });
    await row(page, "seven eleven")
      .getByRole("button", { name: "Remove" })
      .click();
    await expect
      .poll(() => lastSaved(page))
      .toMatchObject({ keep_as_words: [], removed_phrases: [] });
  });

  test("Restore shows only when something was removed", async ({ page }) => {
    await openNumbers(page, { removed_phrases: ["nine to five"] });
    await expect(
      page.getByRole("button", { name: "Restore Built-In Phrases" }),
    ).toBeVisible();
    await expect(page.getByText("nine to five", { exact: true })).toHaveCount(
      0,
    );
  });
});
