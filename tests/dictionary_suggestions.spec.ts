import { test, expect, type Page } from "./test";
import {
  emitTauriEvent,
  installTauriMock,
  setTauriCommand,
  tauriCalls,
  waitForListener,
  DEFAULT_SETTINGS,
} from "./tauriMock";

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
  extra: {
    settings?: Record<string, unknown>;
    learned?: unknown[];
    commands?: Record<string, unknown>;
  } = {},
) => {
  await installTauriMock(page, {
    settings: { suggested_swaps: suggested, ...extra.settings },
    commands: {
      accept_suggested_swap: added,
      dismiss_suggested_swap: null,
      forget_learned: null,
      get_learned_entries: extra.learned ?? [],
      ...extra.commands,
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
    .toEqual([{ ...SWAP, insteadOf: [] }]);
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

// "castrol" is already written as Castro, so a new word for it is a question.
const CASTRO = {
  custom_words: ["Castro"],
  word_aliases: [{ word: "Castro", heard: ["castrol"] }],
};

test("a suggestion for a phrase another entry rewrites asks which word", async ({
  page,
}) => {
  await open(page, [{ heard: "castrol", word: "Kestrel" }], true, {
    settings: CASTRO,
  });
  await expect(page.locator("[data-suggestion]")).toHaveCount(0);
  const row = page.locator("[data-clash]");
  await expect(row).toHaveCount(1);
  await expect(page.getByText("Which Word Was Meant?")).toBeVisible();
  await expect(row).toContainText("Castro or Kestrel?");
  await row.getByRole("button", { name: "Use Kestrel", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "accept_suggested_swap"))
    .toEqual([{ heard: "castrol", word: "Kestrel", insteadOf: ["Castro"] }]);
});

test("a phrase two entries rewrite is one question that names both", async ({
  page,
}) => {
  await open(page, [{ heard: "castrol", word: "Kestrel" }], true, {
    settings: {
      custom_words: ["Castro", "Zibbo"],
      word_aliases: [
        { word: "Castro", heard: ["castrol"], only_with: ["speech"] },
        { word: "Zibbo", heard: ["castrol"], only_with: ["lighter"] },
      ],
    },
  });
  const row = page.locator("[data-clash]");
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("Castro, Zibbo or Kestrel?");
  await row.getByRole("button", { name: "Use Kestrel", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "accept_suggested_swap"))
    .toEqual([
      { heard: "castrol", word: "Kestrel", insteadOf: ["Castro", "Zibbo"] },
    ]);
});

test("a question with long or many names stays readable in its row", async ({
  page,
}) => {
  await page.setViewportSize({ width: 840, height: 640 });
  const long = "Antidisestablishmentarianism";
  await open(
    page,
    [
      { heard: "castrol", word: "Kestrelbrook" },
      { heard: "quell", word: `${long}s` },
    ],
    true,
    {
      settings: {
        custom_words: ["Castro Analytics", "Zibbo Operator", "Vantle", long],
        word_aliases: [
          { word: "Castro Analytics", heard: ["castrol"], only_with: ["a"] },
          { word: "Zibbo Operator", heard: ["castrol"], only_with: ["b"] },
          { word: "Vantle", heard: ["castrol"], only_with: ["c"] },
          { word: long, heard: ["quell"] },
        ],
      },
    },
  );
  const rows = page.locator("[data-clash]");
  await expect(rows).toHaveCount(2);
  for (const row of await rows.all()) {
    const { widths, spills } = await row.evaluate((el) => {
      const box = el.getBoundingClientRect();
      const parts = [...el.children].map((c) => c.getBoundingClientRect());
      return {
        widths: [...el.querySelectorAll("div > span")].map(
          (s) => s.getBoundingClientRect().width,
        ),
        spills:
          el.scrollWidth > el.clientWidth ||
          parts.some((p, i) => p.right > (parts[i + 1]?.left ?? box.right)),
      };
    });
    expect(spills).toBe(false);
    for (const width of widths) expect(width).toBeGreaterThan(20);
  }
  const several = rows.filter({ hasText: "castrol" });
  await expect(several).toContainText(
    "Castro Analytics, Zibbo Operator, Vantle or Kestrelbrook?",
  );
  await several
    .getByRole("button", {
      name: "Keep Castro Analytics, Zibbo Operator, Vantle",
      exact: true,
    })
    .click();
  await expect
    .poll(() => callsTo(page, "dismiss_suggested_swap"))
    .toEqual([{ heard: "castrol", word: "Kestrelbrook" }]);
});

test("a rename takes an unanswered question along", async ({ page }) => {
  await open(page, [], true, {
    settings: { ...CASTRO, custom_words: ["Castro", "Quillon"] },
    learned: [learnedPair("castrol", "Quillon")],
  });
  await page
    .getByRole("button", { name: "Edit Quillon or add what it is heard as" })
    .click();
  const editing = page.locator("[data-editing]");
  await editing
    .getByRole("textbox")
    .and(page.locator('[value="Quillon"]'))
    .fill("Quillan");
  await editing.getByRole("button", { name: "Save", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "save_dictionary"))
    .toMatchObject([
      { edit: { questions: [{ heard: "castrol", word: "Quillan" }] } },
    ]);
});

test("the word that was used until now is not asked about again", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: CASTRO,
    learned: [
      learnedPair("castrol", "Castro"),
      learnedPair("castrol", "Kestrel"),
    ],
  });
  // What the backend answers once Kestrel has the phrase.
  await page.evaluate(() => {
    const w = window as unknown as {
      __tauriTable: Record<string, unknown>;
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      const answer = await invoke(cmd, args);
      const table = w.__tauriTable;
      if (cmd === "accept_suggested_swap")
        table.get_app_settings = {
          ...(table.get_app_settings as object),
          custom_words: ["Castro", "Kestrel"],
          word_aliases: [{ word: "Kestrel", heard: ["castrol"] }],
        };
      if (cmd === "forget_learned") {
        const gone = args as { heard: string; meant: string };
        table.get_learned_entries = (
          table.get_learned_entries as { heard: string; meant: string }[]
        ).filter((l) => l.heard !== gone.heard || l.meant !== gone.meant);
      }
      return answer;
    };
  });
  const row = page.locator("[data-clash]");
  await expect(row).toHaveCount(1);
  await row.getByRole("button", { name: "Use Kestrel", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "forget_learned"))
    .toEqual([{ heard: "castrol", meant: "Castro" }]);
  await expect(row).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: /^Edit Kestrel/ }),
  ).toBeVisible();
  await expect(page.getByText(/castrol/)).toHaveCount(1);
});

test("a suggestion that could not be saved keeps its question and says so", async ({
  page,
}) => {
  await open(page, [{ heard: "castrol", word: "Kestrel" }], true, {
    settings: CASTRO,
    learned: [learnedPair("castrol", "Castro")],
  });
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "accept_suggested_swap") throw "disk full";
      return invoke(cmd, args);
    };
  });
  const row = page.locator("[data-clash]");
  await row.getByRole("button", { name: "Use Kestrel", exact: true }).click();
  await expect(page.getByText("Setting Not Saved").first()).toBeVisible();
  await expect(row).toHaveCount(1);
  expect(await callsTo(page, "forget_learned")).toEqual([]);
});

test("a word that could not take the phrase over changes nothing learned", async ({
  page,
}) => {
  await open(page, [], false, {
    settings: CASTRO,
    learned: [
      learnedPair("castrol", "Castro"),
      learnedPair("castrol", "Kestrel"),
    ],
  });
  await page
    .locator("[data-clash]")
    .getByRole("button", { name: "Use Kestrel", exact: true })
    .click();
  await expect
    .poll(() => callsTo(page, "accept_suggested_swap"))
    .toHaveLength(1);
  await expect(page.getByText(/castrol/).first()).toBeVisible();
  expect(await callsTo(page, "forget_learned")).toEqual([]);
});

test("keeping the current word dismisses the suggestion", async ({ page }) => {
  await open(page, [{ heard: "castrol", word: "Kestrel" }], true, {
    settings: CASTRO,
  });
  await page
    .locator("[data-clash]")
    .getByRole("button", { name: "Keep Castro", exact: true })
    .click();
  await expect
    .poll(() => callsTo(page, "dismiss_suggested_swap"))
    .toEqual([{ heard: "castrol", word: "Kestrel" }]);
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
    settings: CASTRO,
    learned: [
      learnedPair("castrol", "Kestrel"),
      learnedPair("castrol", "Castrol"),
    ],
  });
  const row = page.locator("[data-clash]");
  await expect(row).toHaveCount(1);
  await expect(row).toContainText("Castro or Kestrel?");
  // Neither the clash nor the same-word pair becomes an entry of its own.
  await expect(page.getByRole("button", { name: /^Edit Kestrel/ })).toHaveCount(
    0,
  );
  await expect(
    page.getByRole("button", { name: /^Edit Castrol /i }),
  ).toHaveCount(0);
  await row.getByRole("button", { name: "Keep Castro", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "forget_learned"))
    .toEqual([{ heard: "castrol", meant: "Kestrel" }]);
});

test("a swap both suggested and learned is asked about once", async ({
  page,
}) => {
  await open(page, [{ heard: "castrol", word: "Kestrel" }], true, {
    settings: CASTRO,
    learned: [learnedPair("castrol", "Kestrel")],
  });
  const row = page.locator("[data-clash]");
  await expect(row).toHaveCount(1);
  await row.getByRole("button", { name: "Keep Castro", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "forget_learned"))
    .toEqual([{ heard: "castrol", meant: "Kestrel" }]);
  await expect
    .poll(() => callsTo(page, "dismiss_suggested_swap"))
    .toEqual([{ heard: "castrol", word: "Kestrel" }]);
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
    .poll(async () => (await callsTo(page, "save_dictionary")).at(-1))
    .toMatchObject({
      edit: {
        aliases: {
          after: [
            {
              word: "Redd",
              heard: ["red"],
              replace: "always",
              only_with: ["Rover"],
            },
          ],
        },
      },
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
    .poll(async () => (await callsTo(page, "save_dictionary")).at(-1))
    .toMatchObject({
      edit: {
        aliases: {
          after: [
            {
              word: "Redd",
              heard: ["red"],
              replace: "by_context",
              only_with: ["Rover", "garage"],
            },
          ],
        },
      },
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

test("Save stays in place while the editor opens", async ({ page }) => {
  await open(page, [], true, { settings: { custom_words: ["Vantle"] } });
  await page.evaluate(() => {
    const seen: number[] = [];
    (window as unknown as { __saveTops: number[] }).__saveTops = seen;
    const look = () => {
      const save = [...document.querySelectorAll("button")].find(
        (button) => button.textContent === "Save",
      );
      if (save) seen.push(Math.round(save.getBoundingClientRect().top));
      requestAnimationFrame(look);
    };
    look();
  });
  await page.getByRole("button", { name: /^Edit Vantle/ }).click();
  const heard = page.getByRole("textbox", { name: "Heard As" }).last();
  // The cursor in a field scrolls nothing under the pointer.
  await heard.focus();
  await expect(page.locator("[data-drop-down]")).toHaveCSS("opacity", "1");
  const tops = await page.evaluate(
    () => (window as unknown as { __saveTops: number[] }).__saveTops,
  );
  expect(tops.length).toBeGreaterThan(3);
  expect([...new Set(tops)]).toHaveLength(1);
});

test("removing a learned phrase forgets the pair", async ({ page }) => {
  await open(page, [], true, {
    settings: { custom_words: ["Vantle"] },
    learned: [learnedPair("vant", "Vantle")],
  });
  await page.getByRole("button", { name: /^Edit Vantle/ }).click();
  const heard = page.getByRole("textbox", { name: "Heard As" }).last();
  await heard.fill("");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "forget_learned"))
    .toEqual([{ heard: "vant", meant: "Vantle" }]);
});

test("a learned pair that could not be deleted is tried again", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: CASTRO,
    learned: [learnedPair("castrol", "Kestrel")],
  });
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __forgets: number;
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__forgets = 0;
    // The database refuses the first deletion only.
    w.__TAURI_INTERNALS__.invoke = (cmd, args) =>
      cmd === "forget_learned" && ++w.__forgets === 1
        ? Promise.reject("database is locked")
        : invoke(cmd, args);
  });
  const forgets = () =>
    page.evaluate(() => (window as unknown as { __forgets: number }).__forgets);
  await page
    .locator("[data-clash]")
    .getByRole("button", { name: "Keep Castro", exact: true })
    .click();
  await expect.poll(forgets).toBe(1);
  // The next load tries again, and a deletion that worked is not repeated.
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await expect.poll(forgets).toBe(2);
  await page.evaluate(() => window.dispatchEvent(new Event("focus")));
  await page.waitForTimeout(200);
  expect(await forgets()).toBe(2);
});

test("saving an open edit keeps a phrase added meanwhile", async ({ page }) => {
  await open(page, [], true, { settings: REDD });
  await page.getByRole("button", { name: /^Edit Redd/ }).click();
  await waitForListener(page, "settings-changed");
  await setTauriCommand(page, "get_app_settings", {
    ...DEFAULT_SETTINGS,
    ...REDD,
    word_aliases: [{ word: "Redd", heard: ["red", "read"] }],
  });
  await emitTauriEvent(page, "settings-changed", {});
  await expect(page.getByRole("button", { name: /^Edit Redd/ })).toBeVisible();
  await expect(page.getByText("read", { exact: false }).first()).toBeVisible();
  const only = page.getByRole("textbox", { name: "Context Words" });
  await only.fill("Rover");
  await only.press("Enter");
  await expect
    .poll(async () => (await callsTo(page, "save_dictionary")).at(-1))
    .toMatchObject({
      edit: {
        aliases: { after: [{ word: "Redd", heard: ["red", "read"] }] },
      },
    });
});

test("a finished save leaves the editor opened after it", async ({ page }) => {
  await open(page, [], true, {
    settings: { custom_words: ["Redd", "Zed"] },
  });
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __finishSave?: () => void;
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "save_dictionary")
        await new Promise<void>((done) => (w.__finishSave = done));
      return invoke(cmd, args);
    };
  });
  await page.getByRole("button", { name: /^Edit Redd/ }).click();
  const fields = page.locator("[data-editing] input[type=text]");
  // The fields are Heard As, then the word.
  await fields.first().fill("red");
  await fields.first().press("Enter");
  await page.getByRole("button", { name: /^Edit Zed/ }).click();
  await page.evaluate(() =>
    (window as unknown as { __finishSave: () => void }).__finishSave(),
  );
  await expect.poll(() => callsTo(page, "save_dictionary")).toHaveLength(1);
  await page.waitForTimeout(200);
  await expect(fields.nth(1)).toHaveValue("Zed");
});

test("deleting a word forgets a learned pair another rule wins over", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: {
      custom_words: ["Quillon"],
      word_aliases: [{ word: "Vantle", heard: ["zorp"] }],
    },
    learned: [learnedPair("zorp", "Quillon")],
  });
  await page
    .getByText("Quillon", { exact: true })
    .first()
    .locator(
      "xpath=ancestor::div[.//button[starts-with(@aria-label,'Delete')]][1]",
    )
    .getByRole("button", { name: /^(Delete|Remove)/ })
    .click();
  await expect
    .poll(() => callsTo(page, "forget_learned"))
    .toEqual([{ heard: "zorp", meant: "Quillon" }]);
});

test("a word deleted while learned pairs can't be read forgets the known ones", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: { custom_words: ["Quillon"] },
    learned: [learnedPair("zorp", "Quillon")],
  });
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = (cmd, args) =>
      cmd === "get_learned_entries"
        ? Promise.reject("database is locked")
        : invoke(cmd, args);
  });
  await page
    .getByText("Quillon", { exact: true })
    .first()
    .locator(
      "xpath=ancestor::div[.//button[starts-with(@aria-label,'Delete')]][1]",
    )
    .getByRole("button", { name: /^(Delete|Remove)/ })
    .click();
  await expect
    .poll(() => callsTo(page, "forget_learned"))
    .toContainEqual({ heard: "zorp", meant: "Quillon" });
});

test("a rename takes along a pair learned after the page was read", async ({
  page,
}) => {
  await open(page, [], true, { settings: { custom_words: ["Quillon"] } });
  await page
    .getByRole("button", { name: "Edit Quillon or add what it is heard as" })
    .click();
  await page.evaluate(
    (pair) => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (cmd: string, args?: unknown) => Promise<unknown>;
        };
      };
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = (cmd, args) =>
        cmd === "get_learned_entries"
          ? Promise.resolve([pair])
          : invoke(cmd, args);
    },
    learnedPair("zorp", "Quillon"),
  );
  const editing = page.locator("[data-editing]");
  await editing
    .getByRole("textbox")
    .and(page.locator('[value="Quillon"]'))
    .fill("Quillan");
  await editing.getByRole("button", { name: "Save", exact: true }).click();
  await expect
    .poll(() => callsTo(page, "forget_learned"))
    .toContainEqual({ heard: "zorp", meant: "Quillon" });
  const [{ edit }] = (await callsTo(page, "save_dictionary")) as {
    edit: { aliases: { after: unknown[] } };
  }[];
  expect(edit.aliases.after).toMatchObject([
    { word: "Quillan", heard: ["zorp"] },
  ]);
});

/** Changes what the page gets when it reads the settings again. */
const changeSettings = async (page: Page, change: Record<string, unknown>) => {
  await page.evaluate((change) => {
    const w = window as unknown as {
      __tauriTable: { get_app_settings: Record<string, unknown> };
    };
    Object.assign(w.__tauriTable.get_app_settings, change);
  }, change);
};

const savedAliases = async (page: Page) =>
  (
    (await callsTo(page, "save_dictionary")) as {
      edit: { aliases?: { after: unknown[] } };
    }[]
  ).at(-1)?.edit.aliases?.after;

test("a phrase added from a suggestion shows the rule it gets", async ({
  page,
}) => {
  await open(page, [SWAP]);
  await setTauriCommand(page, "get_everyday_aliases", [SWAP.heard]);
  await changeSettings(page, {
    suggested_swaps: [],
    custom_words: [SWAP.word],
    word_aliases: [{ word: SWAP.word, heard: [SWAP.heard] }],
  });
  await page
    .locator("[data-suggestion]")
    .getByRole("button", { name: "Add", exact: true })
    .click();
  await expect(
    page.getByText(`Heard as “${SWAP.heard}”, replaced when uncertain`),
  ).toBeVisible();
  await page.getByRole("button", { name: `Edit ${SWAP.word}` }).click();
  await expect(
    page.getByRole("group", { name: "When to Replace" }),
  ).toContainText("When Uncertain");
  const heard = page.getByRole("textbox", { name: "Heard As" }).last();
  await heard.fill(`${SWAP.heard}, zorp`);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect
    .poll(() => savedAliases(page))
    .toEqual([{ word: SWAP.word, heard: [SWAP.heard, "zorp"] }]);
});

test("the editor shows the rule a newly typed everyday phrase gets", async ({
  page,
}) => {
  await open(page, [], true, { settings: { custom_words: ["Wryte"] } });
  await page.getByRole("button", { name: "Edit Wryte" }).click();
  await setTauriCommand(page, "get_everyday_aliases", ["write"]);
  const rule = page.getByRole("group", { name: "When to Replace" });
  const heard = page.getByRole("textbox", { name: "Heard As" }).last();
  await heard.fill("zorp");
  await expect(rule).toContainText("Always");
  await heard.fill("write");
  await expect(rule).toContainText("When Uncertain");
  expect(await callsTo(page, "get_everyday_aliases")).toContainEqual({
    typed: ["write"],
  });
});

test("a removed phrase stays out when another entry opens during the save", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: {
      custom_words: ["Quillon", "Tamsin"],
      word_aliases: [
        { word: "Quillon", heard: ["zorp", "velm"] },
        { word: "Tamsin", heard: ["krell"] },
      ],
    },
  });
  await page.getByRole("button", { name: "Edit Quillon" }).click();
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __answer?: () => void;
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "get_learned_entries")
        await new Promise<void>((done) => (w.__answer = done));
      return invoke(cmd, args);
    };
  });
  const heard = page.getByRole("textbox", { name: "Heard As" }).last();
  await heard.fill("zorp");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.waitForFunction(() => "__answer" in window);
  await page.getByRole("button", { name: "Edit Tamsin" }).click();
  await page.evaluate(() =>
    (window as unknown as { __answer: () => void }).__answer(),
  );
  await expect
    .poll(() => savedAliases(page))
    .toEqual([
      { word: "Tamsin", heard: ["krell"] },
      { word: "Quillon", heard: ["zorp"] },
    ]);
});

test("a rename keeps an entry added under its new name during the save", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: { custom_words: ["Quillon"], word_aliases: [] },
  });
  await page.getByRole("button", { name: "Edit Quillon" }).click();
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __answer?: () => void;
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "get_learned_entries" && !w.__answer)
        await new Promise<void>((done) => (w.__answer = done));
      return invoke(cmd, args);
    };
  });
  await page.getByRole("textbox", { name: "Write As" }).last().fill("Tamsin");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.waitForFunction(() => "__answer" in window);
  await page.getByRole("textbox", { name: "Write As" }).first().fill("Tamsin");
  await page.getByRole("textbox", { name: "Heard As" }).first().fill("krell");
  await page.getByRole("button", { name: "Add", exact: true }).click();
  await expect
    .poll(() => savedAliases(page))
    .toEqual([{ word: "Tamsin", heard: ["krell"] }]);
  await page.evaluate(() =>
    (window as unknown as { __answer: () => void }).__answer(),
  );
  await expect(page.getByText("“Tamsin” already has an entry")).toBeVisible();
  expect(await savedAliases(page)).toEqual([
    { word: "Tamsin", heard: ["krell"] },
  ]);
});

test("a detail line that is cut off shows all of it on hover", async ({
  page,
}) => {
  const heard = ["mar low", "marlo", "marlough", "sea side"];
  await open(page, [], true, {
    settings: {
      custom_words: ["Marlowe", "Tamsin"],
      word_aliases: [
        { word: "Marlowe", heard, only_with: ["harbor", "pier"] },
        { word: "Tamsin", heard: ["tam sin"] },
      ],
    },
    commands: { get_everyday_aliases: ["sea side"] },
  });
  const tip = page.getByRole("tooltip");
  await page.getByText("Heard as “mar low”").hover();
  await expect(tip).toBeVisible();
  await expect(tip.locator("span[dir=auto]")).toHaveText([
    "Heard as “mar low”, “marlo”, “marlough”, only with “harbor, pier”",
    "Heard as “sea side”, replaced when uncertain, only with “harbor, pier”",
  ]);
  // A line that shows in full has nothing to add.
  await page.getByText("Heard as “tam sin”").hover();
  await page.waitForTimeout(500);
  await expect(tip).toHaveCount(0);

  // From the keyboard, the line is a stop on the way through its row.
  await page.getByRole("checkbox", { name: "Select Marlowe" }).focus();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  await expect(tip).toContainText("“marlough”");
  await page.getByRole("checkbox", { name: "Select Tamsin" }).focus();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  await expect(
    page.getByRole("button", { name: /^Edit Tamsin/ }),
  ).toBeFocused();
});

test("a cut-off line's tooltip has its uses and a word's own hint", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: {
      custom_words: ["Marlowe", "Tamsin"],
      word_aliases: [{ word: "Marlowe", heard: ["a1", "b2", "c3"] }],
    },
    commands: {
      get_dictionary_counts: [
        { word: "Marlowe", seen: 4, replaced: 3 },
        { word: "Tamsin", seen: 5, replaced: 0 },
      ],
    },
  });
  const tip = page.getByRole("tooltip").locator("span[dir=auto]");
  await page.getByText("Heard as “a1”").hover();
  await expect(tip).toHaveText(["Heard as “a1”, “b2”, “c3”, fixed 3 times"]);
  const hint = page.getByText("Spelling Hint, used 5 times");
  await hint.evaluate((line) => {
    line.style.width = "60px";
  });
  await page.getByText("Tamsin", { exact: true }).hover();
  await hint.hover();
  await expect(tip).toHaveText(["Spelling Hint, used 5 times"]);
});

test("Escape in the delete question keeps the selection", async ({ page }) => {
  await open(page, [], true, {
    settings: { custom_words: ["Marlowe", "Tamsin"] },
  });
  await page.getByRole("checkbox", { name: "Select Marlowe" }).check();
  await page.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(page.getByRole("dialog")).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await expect(
    page.getByRole("checkbox", { name: "Select Marlowe" }),
  ).toBeChecked();
  await expect(
    page.getByRole("button", { name: "Delete", exact: true }),
  ).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(
    page.getByRole("checkbox", { name: "Select Marlowe" }),
  ).not.toBeChecked();
});

test("every line's tooltip shows on Tab and stays inside the window", async ({
  page,
}) => {
  await page.setViewportSize({ width: 840, height: 640 });
  const name = (i: number) => `Quell${String.fromCharCode(97 + i)}`;
  const words = Array.from({ length: 22 }, (_, i) => name(i));
  await open(page, [], true, {
    settings: {
      custom_words: words,
      word_aliases: words.map((word, i) => ({
        word,
        heard: Array.from(
          { length: i % 5 === 0 ? 30 : 3 },
          (_, n) => `a rather long phrase for ${word} number ${n}`,
        ),
      })),
    },
  });
  const tip = page.getByRole("tooltip");
  await page.getByRole("checkbox", { name: `Select ${name(0)}` }).focus();
  for (const [i, word] of words.entries()) {
    const line = page.getByText(`“a rather long phrase for ${word} number 0”`);
    while (
      !(await line
        .first()
        .evaluate((el) => el.closest("[tabindex]") === document.activeElement))
    )
      await page.keyboard.press("Tab");
    // Reaching it may scroll the list, which must not close the tooltip.
    await page.waitForTimeout(120);
    await expect(tip).toContainText(`${word} number 2`);
    if (i % 5 === 0) await expect(tip).toContainText("10 more");
    const box = (await tip.boundingBox())!;
    expect(box.y, word).toBeGreaterThanOrEqual(0);
    expect(box.y + box.height, word).toBeLessThanOrEqual(640);
  }
});

test("a very long tooltip stays inside the window", async ({ page }) => {
  await page.setViewportSize({ width: 840, height: 640 });
  const long = (kind: string, i: number) =>
    `${kind} number ${i} that goes on and on for a good while`;
  const list = (kind: string, count: number) =>
    Array.from({ length: count }, (_, i) => long(kind, i));
  await open(page, [], true, {
    settings: {
      custom_words: ["Marlowe"],
      word_aliases: [
        {
          word: "Marlowe",
          heard: [...list("phrase", 30), ...list("everyday", 30)],
          only_with: list("context", 40),
        },
      ],
    },
    commands: { get_everyday_aliases: list("everyday", 30) },
  });
  await page.getByText("Heard as “phrase number 0").hover();
  const tip = page.getByRole("tooltip");
  await expect(tip).toBeVisible();
  await expect(tip).toContainText("context number 11");
  await expect(tip).not.toContainText("context number 12");
  const box = (await tip.boundingBox())!;
  expect(box.y).toBeGreaterThanOrEqual(0);
  expect(box.y + box.height).toBeLessThanOrEqual(640);
});

test("everyday and other phrases of one word each show their rule", async ({
  page,
}) => {
  const aliases = [{ word: "Seaglass", heard: ["sea glass", "zorp"] }];
  await open(page, [], true, {
    settings: { custom_words: ["Seaglass"], word_aliases: aliases },
    commands: { get_everyday_aliases: ["sea glass"] },
  });
  await expect(
    page.getByText(
      "Heard as “zorp” · Heard as “sea glass”, replaced when uncertain",
    ),
  ).toBeVisible();
  await page.getByRole("button", { name: "Edit Seaglass" }).click();
  const rule = page.getByRole("group", { name: "When to Replace" });
  await expect(rule).toContainText("Always");
  // What is left when the other one goes is still an everyday phrase.
  await page
    .getByRole("textbox", { name: "Heard As" })
    .last()
    .fill("sea glass");
  await expect(rule).toContainText("When Uncertain");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect
    .poll(() => savedAliases(page))
    .toEqual([{ word: "Seaglass", heard: ["sea glass"] }]);
});

test("a phrase that arrives while an edit is being saved is kept", async ({
  page,
}) => {
  await open(page, [], true, {
    settings: {
      custom_words: ["Quillon"],
      word_aliases: [{ word: "Quillon", heard: ["zorp"] }],
    },
  });
  await page.getByRole("button", { name: "Edit Quillon" }).click();
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __answer?: () => void;
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "get_learned_entries")
        await new Promise<void>((done) => (w.__answer = done));
      return invoke(cmd, args);
    };
  });
  const heard = page.getByRole("textbox", { name: "Heard As" }).last();
  await heard.fill("zorp, velm");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await page.waitForFunction(() => "__answer" in window);
  await changeSettings(page, {
    word_aliases: [{ word: "Quillon", heard: ["zorp", "krell"] }],
  });
  const reads = (await callsTo(page, "get_app_settings")).length;
  await emitTauriEvent(page, "settings-changed", { setting: "word_aliases" });
  await expect
    .poll(async () => (await callsTo(page, "get_app_settings")).length)
    .toBeGreaterThan(reads);
  await page.waitForTimeout(100);
  await page.evaluate(() =>
    (window as unknown as { __answer: () => void }).__answer(),
  );
  await expect
    .poll(() => savedAliases(page))
    .toEqual([{ word: "Quillon", heard: ["zorp", "velm", "krell"] }]);
});
