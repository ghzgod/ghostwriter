import { test, expect, type Page } from "./test";
import { installTauriMock, tauriCalls } from "./tauriMock";

const MAC = {
  "plugin:macos-permissions|check_accessibility_permission": true,
  "plugin:macos-permissions|check_microphone_permission": true,
};

const open = async (
  page: Page,
  settings: Record<string, unknown> = {},
  commands: Record<string, unknown> = {},
) => {
  await installTauriMock(page, {
    platform: "macos",
    settings,
    commands: { ...MAC, ...commands },
  });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  await expect(
    page.getByRole("heading", { name: "Dictionary", exact: true }),
  ).toBeVisible();
};

const writes = async (page: Page, cmd: string) =>
  (await tauriCalls(page)).filter((c) => c.cmd === cmd).map((c) => c.args);

const row = (page: Page, word: string) =>
  page
    .locator("div[data-movable], div[data-row-size]", { hasText: word })
    .first();

const WORDS = ["Siobhan", "Kubernetes", "Zed"];

// The stored loop from the bug report: each entry rewrote the other's word.
const LOOP = {
  custom_words: ["post grass", "Postgres"],
  word_aliases: [
    { word: "post grass", heard: ["Postgres"], replace: "always" },
    { word: "Postgres", heard: ["Post Grass"], replace: "always" },
  ],
};

test.describe("Dictionary: priority", () => {
  test("the glyph shows the priority and its menu sets it", async ({
    page,
  }) => {
    await open(page, {
      custom_words: WORDS,
      dictionary_meta: [
        { word: "Zed", priority: "high", origin: null, added_at: null },
        { word: "Kubernetes", priority: "low", origin: null, added_at: null },
      ],
    });
    const glyph = (word: string) =>
      page.getByRole("button", { name: new RegExp(`^Priority of ${word}:`) });
    await expect(glyph("Zed").locator("svg")).toHaveAttribute(
      "data-priority",
      "high",
    );
    await expect(glyph("Siobhan").locator("svg")).toHaveAttribute(
      "data-priority",
      "medium",
    );
    await expect(glyph("Kubernetes").locator("svg")).toHaveAttribute(
      "data-priority",
      "low",
    );

    await glyph("Siobhan").click();
    const items = page.locator(
      "div.fixed button[data-chosen], div.fixed button",
    );
    await expect(items.filter({ hasText: "High" })).toHaveCount(1);
    await expect(items.filter({ hasText: "Medium" })).toHaveCount(1);
    await expect(items.filter({ hasText: "Low" })).toHaveCount(1);
    await expect(
      page.locator('div.fixed button[data-chosen="true"]'),
    ).toHaveText("Medium");
    await items.filter({ hasText: "Low" }).click();

    const metaWrites = await writes(page, "save_dictionary");
    expect(metaWrites.at(-1)).toMatchObject({
      edit: {
        meta: {
          after: [
            { word: "Zed", priority: "high", origin: null, added_at: null },
            {
              word: "Kubernetes",
              priority: "low",
              origin: null,
              added_at: null,
            },
            { word: "Siobhan", priority: "low", origin: null, added_at: null },
          ],
        },
      },
    });
    await expect(glyph("Siobhan").locator("svg")).toHaveAttribute(
      "data-priority",
      "low",
    );
  });

  test("a folder's default priority reaches its words", async ({ page }) => {
    await open(page, {
      custom_words: WORDS,
      dictionary_folders: [
        { name: "Tech", words: ["Kubernetes"], collapsed: false },
      ],
    });
    await expect(
      page
        .getByRole("button", { name: /^Priority of Kubernetes:/ })
        .locator("svg"),
    ).toHaveAttribute("data-priority", "medium");
    await page.locator('[data-folder="Tech"]').hover();
    await page
      .getByRole("button", { name: "Set default priority for Tech" })
      .click();
    await page
      .locator("div.fixed button")
      .filter({ hasText: "High Priority" })
      .click();
    const { edit } = (await writes(page, "save_dictionary")).at(-1) as {
      edit: { folders: { after: { name: string; priority?: string }[] } };
    };
    expect(edit.folders.after[0]).toMatchObject({
      name: "Tech",
      priority: "high",
    });
    await expect(
      page
        .getByRole("button", { name: /^Priority of Kubernetes:/ })
        .locator("svg"),
    ).toHaveAttribute("data-priority", "high");
  });

  test("filter and sort by priority", async ({ page }) => {
    await open(page, {
      custom_words: ["Alpha", "Bravo", "Charlie", "Delta"],
      dictionary_meta: [
        { word: "Charlie", priority: "high", origin: null, added_at: null },
        { word: "Alpha", priority: "low", origin: null, added_at: null },
      ],
    });
    const names = () =>
      page
        .getByRole("button", { name: /^Priority of / })
        .evaluateAll((els) =>
          els.map((e) => e.getAttribute("aria-label")!.split(":")[0]),
        );
    expect(await names()).toEqual([
      "Priority of Alpha",
      "Priority of Bravo",
      "Priority of Charlie",
      "Priority of Delta",
    ]);
    await page.getByRole("button", { name: "A to Z" }).click();
    await page
      .locator("div.fixed button")
      .filter({ hasText: "High First" })
      .click();
    expect((await names())[0]).toBe("Priority of Charlie");
    expect((await names()).at(-1)).toBe("Priority of Alpha");

    await page.getByRole("button", { name: "All Priorities" }).click();
    await page
      .locator("div.fixed button")
      .filter({ hasText: "Low Priority" })
      .click();
    expect(await names()).toEqual(["Priority of Alpha"]);
  });

  test("an entry's origin shows on its detail line", async ({ page }) => {
    await open(page, {
      custom_words: WORDS,
      dictionary_meta: [
        {
          word: "Zed",
          priority: null,
          origin: "edits",
          added_at: Date.UTC(2026, 11, 6, 12),
        },
      ],
    });
    await row(page, "Zed").getByText("Spelling Hint").hover();
    await expect(page.getByRole("tooltip")).toHaveText(
      "Learned from edits, Dec 6",
    );
    await row(page, "Siobhan").getByText("Spelling Hint").hover();
    await expect(page.getByRole("tooltip")).toHaveCount(0);
  });
});

test.describe("Dictionary: heard as", () => {
  test("the subtitle reads from what is heard to what is written", async ({
    page,
  }) => {
    await open(
      page,
      {
        custom_words: ["Siobhan", "Kubernetes", "Zed"],
        word_aliases: [
          { word: "Siobhan", heard: ["shiv on"], replace: "always" },
          { word: "Kubernetes", heard: ["cooper netties", "cuber"] },
          { word: "Zed", heard: ["said", "zedd", "z ed"], replace: "always" },
        ],
      },
      {
        get_dictionary_counts: [{ word: "Siobhan", seen: 4, replaced: 3 }],
      },
    );
    await expect(
      page.getByText("Heard as “shiv on”, fixed 3 times"),
    ).toBeVisible();
    await expect(
      page.getByText("Heard as “cooper netties” and “cuber”"),
    ).toBeVisible();
    await expect(
      page.getByText("Heard as “said”, “zedd” and 1 more"),
    ).toBeVisible();
    await expect(page.getByText(/Always replaces/)).toHaveCount(0);
  });

  test("the Add form reads Heard As, an arrow, then Write As", async ({
    page,
  }) => {
    await open(page);
    const heard = page.getByRole("textbox", { name: "Heard As" });
    const write = page.getByRole("textbox", { name: "Write As" });
    await expect(heard).toBeVisible();
    await expect(write).toBeVisible();
    const [h, w] = await Promise.all([
      heard.boundingBox(),
      write.boundingBox(),
    ]);
    expect(h!.x).toBeLessThan(w!.x);
  });
});

test.describe("Dictionary: High means always", () => {
  const settings = {
    custom_words: ["Seaglass", "Zed"],
    word_aliases: [
      { word: "Seaglass", heard: ["sea glass"] },
      { word: "Zed", heard: ["said zed"] },
    ],
    dictionary_meta: [
      { word: "Seaglass", priority: "high", origin: null, added_at: null },
    ],
  };
  const everyday = { get_everyday_aliases: ["sea glass", "said zed"] };

  test("a High entry does not claim When Unsure, a Medium one does", async ({
    page,
  }) => {
    await open(page, settings, everyday);
    await expect(
      page.getByText("Heard as “sea glass”", { exact: true }),
    ).toBeVisible();
    await expect(
      page.getByText("Heard as “said zed”, replaced when uncertain"),
    ).toBeVisible();
  });

  test("the edit form shows Always for a High entry", async ({ page }) => {
    await open(page, settings, everyday);
    await page.getByRole("button", { name: /^Edit Seaglass/ }).click();
    await expect(
      page.getByRole("button", { name: "Always" }).first(),
    ).toBeVisible();
    await page.getByRole("button", { name: "Cancel" }).click();
    await page.getByRole("button", { name: /^Edit Zed/ }).click();
    await expect(
      page.getByRole("button", { name: "When Uncertain" }).first(),
    ).toBeVisible();
  });

  for (const wordFirst of [false, true]) {
    test(`a priority changed ${wordFirst ? "after" : "before"} the first context word leaves By Context`, async ({
      page,
    }) => {
      await open(page, settings, everyday);
      await page.getByRole("button", { name: /^Edit Seaglass/ }).click();
      const context = page.locator("input[data-only-with]");
      if (wordFirst) await context.fill("beach");
      await page
        .getByRole("button", { name: /^Priority of Seaglass:/ })
        .click();
      await page
        .locator("div.fixed button")
        .filter({ hasText: "Medium" })
        .click();
      if (!wordFirst) await context.fill("beach");
      await expect(
        page
          .getByRole("group", { name: "When to Replace" })
          .getByRole("button", { name: "By Context" }),
      ).toBeVisible();
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect
        .poll(async () => (await writes(page, "save_dictionary")).at(-1))
        .toMatchObject({
          edit: {
            aliases: {
              after: expect.arrayContaining([
                expect.objectContaining({
                  word: "Seaglass",
                  replace: "by_context",
                  only_with: ["beach"],
                }),
              ]),
            },
          },
        });
    });
  }
});

test.describe("Dictionary: conflicts", () => {
  test("Add refuses a word another entry already replaces", async ({
    page,
  }) => {
    await open(page, {
      custom_words: ["Postgres", "Zed"],
      word_aliases: [
        { word: "Postgres", heard: ["Post Grass"], replace: "always" },
      ],
    });
    await page.getByRole("textbox", { name: "Write As" }).fill("post grass");
    const alert = page.getByRole("alert");
    await expect(alert).toContainText(
      "Conflicts with “Postgres”, which already replaces this",
    );
    const add = page.getByRole("button", { name: "Add", exact: true });
    await expect(add).toBeDisabled();
    await page.getByRole("textbox", { name: "Write As" }).press("Enter");
    expect(await writes(page, "save_dictionary")).toEqual([]);
    // The word is already on Postgres, so a merge adds nothing: no button.
    await expect(alert.getByRole("button", { name: /Merge Into/ })).toHaveCount(
      0,
    );

    // The merge button folds the entry into the existing one instead.
    await page.getByRole("textbox", { name: "Heard As" }).fill("pos grass");
    await alert.getByRole("button", { name: "Merge Into “Postgres”" }).click();
    const { edit } = (await writes(page, "save_dictionary")).at(-1) as {
      edit: {
        words?: unknown;
        aliases: { after: { word: string; heard: string[] }[] };
      };
    };
    expect(edit.aliases.after).toEqual([
      {
        word: "Postgres",
        heard: ["Post Grass", "pos grass"],
        replace: "always",
      },
    ]);
    expect(edit.words).toBeUndefined();
    await expect(page.getByRole("alert")).toHaveCount(0);
  });

  test("Add refuses a heard phrase that is another entry's word, and spacing twins", async ({
    page,
  }) => {
    await open(page, { custom_words: ["Postgres", "Sun Dial"] });
    await page.getByRole("textbox", { name: "Heard As" }).fill("postgres");
    await page.getByRole("textbox", { name: "Write As" }).fill("post grass");
    await expect(page.getByRole("alert")).toContainText(
      "Conflicts with “Postgres”, which is already a word in the Dictionary",
    );
    await page.getByRole("textbox", { name: "Heard As" }).fill("");
    await page.getByRole("textbox", { name: "Write As" }).fill("Sun-Dial");
    await expect(page.getByRole("alert")).toContainText(
      "Conflicts with “Sun Dial”, which is the same word apart from spacing or hyphens",
    );
    await page.getByRole("textbox", { name: "Write As" }).fill("Zed");
    await expect(page.getByRole("alert")).toHaveCount(0);
    await expect(
      page.getByRole("button", { name: "Add", exact: true }),
    ).toBeEnabled();
  });

  test("Edit refuses a conflicting change too", async ({ page }) => {
    await open(page, { custom_words: ["Postgres", "Zed"] });
    await page.getByRole("button", { name: /^Edit Zed/ }).click();
    const write = page.getByRole("textbox", { name: "Write As" }).last();
    await write.fill("Post-gres");
    await expect(page.getByRole("alert")).toContainText("Conflicts with");
    await expect(page.getByRole("button", { name: "Save" })).toBeDisabled();
  });

  test("a stored conflict is flagged on its rows and listed to resolve", async ({
    page,
  }) => {
    await open(page, LOOP);
    const notice = page.locator("[data-conflicts]");
    await expect(notice.getByText("Conflicts", { exact: true })).toBeVisible();
    await expect(notice.getByText("“post grass” and “Postgres”")).toBeVisible();
    await expect(
      notice.getByText(
        "“post grass” is heard as “Postgres”, and “Postgres” is heard as “Post Grass”",
      ),
    ).toBeVisible();
    await expect(page.locator("[data-conflict]")).toHaveCount(2);

    await page.locator("[data-conflict]").first().hover();
    await expect(page.getByRole("tooltip")).toContainText("Conflicts with “");

    await notice.getByRole("button", { name: "Keep “Postgres”" }).click();
    expect((await writes(page, "save_dictionary")).at(-1)).toMatchObject({
      edit: {
        words: { after: ["Postgres"] },
        aliases: {
          after: [
            { word: "Postgres", heard: ["Post Grass"], replace: "always" },
          ],
        },
      },
    });
    await expect(page.locator("[data-conflicts]")).toHaveCount(0);
    await expect(page.locator("[data-conflict]")).toHaveCount(0);
  });

  test("Keep This keeps the first entry", async ({ page }) => {
    await open(page, LOOP);
    await page
      .locator("[data-conflicts]")
      .getByRole("button", { name: "Keep “post grass”" })
      .click();
    expect((await writes(page, "save_dictionary")).at(-1)).toMatchObject({
      edit: { words: { after: ["post grass"] } },
    });
    await expect(page.locator("[data-conflicts]")).toHaveCount(0);
  });
});
