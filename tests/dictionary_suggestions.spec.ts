import { test, expect, type Page } from "./test";
import { installTauriMock, tauriCalls } from "./tauriMock";

/**
 * A word fix typed the same way twice in the Ghost Bar waits on the
 * Dictionary page as a suggestion. Nothing changes until the person adds it,
 * and dismissing it blocks it for good.
 */

const SWAP = { heard: "cube or net", word: "Kubernetes" };

const open = async (
  page: Page,
  suggested: { heard: string; word: string }[],
  added = true,
  extra: { settings?: Record<string, unknown>; learned?: unknown[] } = {},
) => {
  await installTauriMock(page, {
    settings: { suggested_swaps: suggested, ...extra.settings },
    commands: {
      accept_suggested_swap: added,
      dismiss_suggested_swap: null,
      forget_learned: null,
      get_learned_entries: extra.learned ?? [],
    },
  });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  await expect(
    page.getByRole("heading", { name: "Dictionary", exact: true }),
  ).toBeVisible();
};

const callsTo = async (page: Page, cmd: string) =>
  (await tauriCalls(page)).filter((c) => c.cmd === cmd).map((c) => c.args);

test("no suggestions, no group", async ({ page }) => {
  await open(page, []);
  await expect(page.getByText("Suggested From Edits")).toHaveCount(0);
});

test("a suggestion shows what was heard and what would be written", async ({
  page,
}) => {
  await open(page, [SWAP]);
  const row = page.locator("[data-suggestion]");
  await expect(row).toHaveCount(1);
  await expect(page.getByText("Suggested From Edits")).toBeVisible();
  await expect(row).toContainText("cube or net");
  await expect(row).toContainText("Kubernetes");
  await expect(row.locator("svg.lucide-arrow-right")).toHaveCount(1);
});

test("Add sends the suggestion to the Dictionary", async ({ page }) => {
  await open(page, [SWAP]);
  await page
    .locator("[data-suggestion]")
    .getByRole("button", { name: "Add", exact: true })
    .click();
  await expect
    .poll(() => callsTo(page, "accept_suggested_swap"))
    .toEqual([{ ...SWAP, takeOver: false }]);
  expect(await callsTo(page, "dismiss_suggested_swap")).toEqual([]);
});

test("Dismiss blocks the suggestion instead of adding it", async ({ page }) => {
  await open(page, [SWAP]);
  await page
    .locator("[data-suggestion]")
    .getByRole("button", { name: "Dismiss", exact: true })
    .click();
  await expect
    .poll(() => callsTo(page, "dismiss_suggested_swap"))
    .toEqual([SWAP]);
  expect(await callsTo(page, "accept_suggested_swap")).toEqual([]);
});

test("an Add that clashes with another entry says so", async ({ page }) => {
  await open(page, [SWAP], false);
  await page
    .locator("[data-suggestion]")
    .getByRole("button", { name: "Add", exact: true })
    .click();
  await expect(
    page
      .getByText(
        "Another entry already catches cube or net, so Kubernetes wasn't added.",
      )
      .first(),
  ).toBeVisible();
});

test("Add and Dismiss line up with the row's text", async ({ page }) => {
  await open(page, [SWAP]);
  const row = page.locator("[data-suggestion]");
  const centers = await row.evaluate((el) => {
    const mid = (n: Element) => {
      const r = n.getBoundingClientRect();
      return r.top + r.height / 2;
    };
    return [...el.querySelectorAll(":scope > div > span, :scope > button")].map(
      mid,
    );
  });
  expect(centers.length).toBe(4);
  expect(
    Math.max(...centers) - Math.min(...centers),
    JSON.stringify(centers),
  ).toBeLessThanOrEqual(1);
});

// "so" is already written as Sure, so a new word for it is a question.
const SURE = {
  custom_words: ["Sure"],
  word_aliases: [{ word: "Sure", heard: ["so"] }],
};

test("a suggestion for a phrase another entry rewrites asks which word", async ({
  page,
}) => {
  await open(page, [{ heard: "so", word: "Sew" }], true, { settings: SURE });
  await expect(page.locator("[data-suggestion]")).toHaveCount(0);
  const row = page.locator("[data-clash]");
  await expect(row).toHaveCount(1);
  await expect(page.getByText("Which Word Was Meant?")).toBeVisible();
  await expect(row).toContainText("Sure or Sew?");
  await row.getByRole("button", { name: "Use Sew", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "accept_suggested_swap"))
    .toEqual([{ heard: "so", word: "Sew", takeOver: true }]);
});

test("keeping the current word dismisses the suggestion", async ({ page }) => {
  await open(page, [{ heard: "so", word: "Sew" }], true, { settings: SURE });
  await page
    .locator("[data-clash]")
    .getByRole("button", { name: "Keep Sure", exact: true })
    .click();
  await expect
    .poll(() => callsTo(page, "dismiss_suggested_swap"))
    .toEqual([{ heard: "so", word: "Sew" }]);
  expect(await callsTo(page, "accept_suggested_swap")).toEqual([]);
});

const learnedPair = (heard: string, meant: string) => ({
  heard,
  meant,
  stage: "Ask",
  confirmed: 1,
  rejected: 0,
  mics: [],
  apps: [],
});

test("a learned word that clashes asks instead of adding a second row", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: SURE,
    learned: [learnedPair("so", "Sew"), learnedPair("so", "So")],
  });
  const row = page.locator("[data-clash]");
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("Sure or Sew?");
  // Neither the clash nor the same-word pair becomes an entry of its own.
  await expect(page.getByRole("button", { name: /^Edit Sew/ })).toHaveCount(0);
  await expect(page.getByRole("button", { name: /^Edit So /i })).toHaveCount(0);
  await row.getByRole("button", { name: "Keep Sure", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "forget_learned"))
    .toEqual([{ heard: "so", meant: "Sew" }]);
});

const REDD = {
  custom_words: ["Redd"],
  word_aliases: [{ word: "Redd", heard: ["red"] }],
};

test("Context Words tie an entry to a word in the same sentence", async ({
  page,
}) => {
  await open(page, [], true, { settings: REDD });
  await page.getByRole("button", { name: /^Edit Redd/ }).click();
  const only = page.getByRole("textbox", { name: "Context Words" });
  await expect(only).toHaveAttribute("placeholder", "Like sister, birthday");
  await only.fill("Rover");
  await only.press("Enter");
  await expect
    .poll(async () => (await callsTo(page, "update_word_aliases")).at(-1))
    .toEqual({
      aliases: [
        {
          word: "Redd",
          heard: ["red"],
          replace: "always",
          only_with: ["Rover"],
        },
      ],
    });
});

test("a row tied to a word says so", async ({ page }) => {
  await open(page, [], true, {
    settings: {
      ...REDD,
      word_aliases: [{ word: "Redd", heard: ["red"], only_with: ["Rover"] }],
    },
  });
  await expect(
    page.getByText("Heard as “red”, only with “Rover”"),
  ).toBeVisible();
});

test("Context Words line up with the rule beside them and the word above", async ({
  page,
}) => {
  await open(page, [], true, { settings: REDD });
  await page.getByRole("button", { name: /^Edit Redd/ }).click();
  const only = page.getByRole("textbox", { name: "Context Words" });
  const rule = page.getByRole("group", { name: "When to Replace" });
  const [a, b] = [await only.boundingBox(), await rule.boundingBox()];
  expect(
    a && b && Math.abs(a.y + a.height / 2 - (b.y + b.height / 2)),
  ).toBeLessThanOrEqual(1);
  expect(a && b && Math.abs(a.height - b.height)).toBeLessThanOrEqual(1);
  const word = await page
    .getByRole("textbox", { name: "Write As" })
    .last()
    .boundingBox();
  expect(a && word && Math.abs(a.x - word.x)).toBeLessThanOrEqual(1);
  expect(a && word && Math.abs(a.width - word.width)).toBeLessThanOrEqual(1);
});

test("the first context word moves a rule that waits for doubt to By Context", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: {
      ...REDD,
      word_aliases: [{ word: "Redd", heard: ["red"], replace: "when_unsure" }],
    },
  });
  await page.getByRole("button", { name: /^Edit Redd/ }).click();
  const rule = page.getByRole("group", { name: "When to Replace" });
  await expect(rule).toContainText("When Uncertain");
  const words = page.getByRole("textbox", { name: "Context Words" });
  await words.fill("Rover, garage");
  await expect(rule).toContainText("By Context");
  await words.press("Enter");
  await expect
    .poll(async () => (await callsTo(page, "update_word_aliases")).at(-1))
    .toEqual({
      aliases: [
        {
          word: "Redd",
          heard: ["red"],
          replace: "by_context",
          only_with: ["Rover", "garage"],
        },
      ],
    });
});

test("the example words are plain, in the language you speak", async ({
  page,
}) => {
  await open(page, []);
  const heard = page.getByRole("textbox", { name: "Heard As" });
  const word = page.getByRole("textbox", { name: "Write As" });
  await expect(heard).toHaveAttribute("placeholder", "Like Catherine");
  await expect(word).toHaveAttribute("placeholder", "Like Kathryn");
});

test("the example words follow the first spoken language", async ({ page }) => {
  await open(page, [], true, { settings: { spoken_languages: ["es-MX"] } });
  await expect(page.getByRole("textbox", { name: "Heard As" })).toHaveAttribute(
    "placeholder",
    "Como Jiménez",
  );
  await expect(page.getByRole("textbox", { name: "Write As" })).toHaveAttribute(
    "placeholder",
    "Como Giménez",
  );
});
