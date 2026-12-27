import { test, expect, type Page } from "./test";
import { installTauriMock, tauriCalls } from "./tauriMock";

/** A dictionary write waits until it is answered, as on a slow or full disk. */
type Held = {
  __TAURI_INTERNALS__: {
    invoke: (cmd: string, args?: unknown) => Promise<unknown>;
  };
  __held?: (ok: boolean) => void;
};

const open = async (page: Page, settings: Record<string, unknown> = {}) => {
  await installTauriMock(page, {
    platform: "macos",
    settings,
    commands: {
      "plugin:macos-permissions|check_accessibility_permission": true,
      "plugin:macos-permissions|check_microphone_permission": true,
    },
  });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  await expect(
    page.getByRole("heading", { name: "Dictionary", exact: true }),
  ).toBeVisible();
  await page.evaluate(() => {
    const w = window as unknown as Held;
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (/^(save_dictionary|(change|update)_)/.test(cmd))
        await new Promise<void>((done, fail) => {
          w.__held = (ok) => (ok ? done() : fail("disk full"));
        });
      return invoke(cmd, args);
    };
  });
};

/** What each write of a list holds: the `typed` of its last entry, all told. */
const written = async (page: Page, cmd: string, arg: string) =>
  (await tauriCalls(page))
    .filter((c) => c.cmd === cmd)
    .map((c) =>
      (c.args as Record<string, { typed: string }[]>)[arg].map((e) => e.typed),
    );

const answer = async (page: Page, ok: boolean) => {
  await page.waitForFunction(() => (window as unknown as Held).__held);
  await page.evaluate((ok) => {
    const w = window as unknown as Held;
    w.__held!(ok);
    delete w.__held;
  }, ok);
};

/** The notice that says a write failed; by then the old lists are back. */
const failed = (page: Page) =>
  expect(page.getByText(/Setting not saved/i).first()).toBeVisible();

test("a new word stays typed until it is saved", async ({ page }) => {
  await open(page);
  const heard = page.getByRole("textbox", { name: "Heard As" });
  const word = page.getByRole("textbox", { name: "Write As" });
  const add = page.getByRole("button", { name: "Add", exact: true });
  await heard.fill("zorp");
  await word.fill("Zorblatt");
  await add.click();
  await answer(page, false);
  await failed(page);
  await expect(heard).toHaveValue("zorp");
  await expect(word).toHaveValue("Zorblatt");

  await add.click();
  await answer(page, true);
  await expect(heard).toHaveValue("");
  await expect(word).toHaveValue("");
});

test("adding the same word twice waits for the first save", async ({
  page,
}) => {
  await open(page);
  const word = page.getByRole("textbox", { name: "Write As" });
  await word.fill("Zorblatt");
  await word.press("Enter");
  await word.press("Enter");
  await page.waitForTimeout(200);
  await expect(word).toHaveValue("Zorblatt");
  await answer(page, false);
  await failed(page);
  await expect(word).toHaveValue("Zorblatt");
});

test("what is typed while a word is saved is kept", async ({ page }) => {
  await open(page);
  const word = page.getByRole("textbox", { name: "Write As" });
  await word.fill("Zorblatt");
  await word.press("Enter");
  await word.fill("Quillon");
  await answer(page, true);
  await page.waitForTimeout(200);
  await expect(word).toHaveValue("Quillon");
});

test("a merged phrase stays typed until it is saved", async ({ page }) => {
  await open(page, {
    custom_words: ["Quillon"],
    word_aliases: [{ word: "Quillon", heard: ["zorp"] }],
  });
  const heard = page.getByRole("textbox", { name: "Heard As" });
  const word = page.getByRole("textbox", { name: "Write As" });
  await heard.fill("Quillon, quell");
  await word.fill("Vantle");
  await page.getByRole("button", { name: /^Merge/ }).click();
  await answer(page, false);
  await failed(page);
  await expect(heard).toHaveValue("Quillon, quell");
  await expect(word).toHaveValue("Vantle");
});

test("a new folder's name comes back when it is not saved", async ({
  page,
}) => {
  await open(page, { custom_words: ["Quillon"] });
  await page.getByRole("button", { name: "New Folder", exact: true }).click();
  const name = page.getByRole("textbox", { name: "Folder Name" });
  await name.fill("Zorblatt");
  await name.press("Enter");
  await answer(page, false);
  await failed(page);
  await expect(name).toHaveValue("Zorblatt");
});

test("a folder's new name comes back when it is not saved", async ({
  page,
}) => {
  await open(page, {
    custom_words: ["Quillon"],
    dictionary_folders: [{ name: "Vantle", words: [], collapsed: false }],
  });
  await page.getByRole("button", { name: "Rename Vantle" }).click();
  const name = page.getByRole("textbox", { name: "Folder Name" });
  await name.fill("Zorblatt");
  await name.press("Enter");
  await answer(page, false);
  await failed(page);
  await expect(name).toHaveValue("Zorblatt");
});

/** Submits the open dialog: kept when the save fails, closed once saved. */
const keepsDraft = async (page: Page, submit: string, field: string) => {
  const dialog = page.getByRole("dialog");
  const input = dialog.getByPlaceholder(field, { exact: true });
  const typed = await input.inputValue();
  const button = dialog.getByRole("button", { name: submit, exact: true });
  await button.click();
  await answer(page, false);
  await failed(page);
  await expect(input).toHaveValue(typed);
  await button.click();
  await answer(page, true);
  await expect(dialog).toHaveCount(0);
};

test("a number rule stays in its dialog until saved", async ({ page }) => {
  await open(page);
  await page.getByRole("tab", { name: "Numbers" }).click();
  await page.getByRole("button", { name: "Add Rule" }).click();
  await page.getByPlaceholder("nine one one").fill("zorp one");
  await page.getByPlaceholder("911").fill("71");
  await keepsDraft(page, "Add", "nine one one");
});

test("a kept phrase stays in its dialog until saved", async ({ page }) => {
  await open(page);
  await page.getByRole("tab", { name: "Numbers" }).click();
  await page.getByRole("button", { name: "Add Phrase", exact: true }).click();
  await page.getByPlaceholder("catch twenty two").fill("one vantle");
  await keepsDraft(page, "Add", "catch twenty two");
});

test("a punctuation mark stays in its dialog until saved", async ({ page }) => {
  await open(page);
  await page.getByRole("tab", { name: "Punctuation" }).click();
  await page.getByRole("button", { name: "Add Mark…" }).click();
  await page.getByPlaceholder("smiley").fill("zorp");
  await page.getByPlaceholder(":)").fill("~");
  await keepsDraft(page, "Add", "smiley");
});

test("an edited pattern stays in its dialog until saved", async ({ page }) => {
  await open(page, {
    spoken_patterns: [
      { name: "Vantle", said: "vantle", typed: "~", enabled: true },
    ],
  });
  await page.getByRole("tab", { name: "Patterns", exact: true }).click();
  await page.getByRole("button", { name: "Edit Vantle" }).click();
  const dialog = page.getByRole("dialog");
  const name = dialog.getByRole("textbox").first();
  await name.fill("Zorblatt");
  const save = dialog.getByRole("button", { name: "Save", exact: true });
  await save.click();
  await answer(page, false);
  await failed(page);
  await expect(name).toHaveValue("Zorblatt");
  await save.click();
  await answer(page, true);
  await expect(dialog).toHaveCount(0);
});

test("a dialog typed in while saving stays open", async ({ page }) => {
  await open(page);
  await page.getByRole("tab", { name: "Numbers" }).click();
  await page.getByRole("button", { name: "Add Phrase", exact: true }).click();
  const field = page.getByPlaceholder("catch twenty two");
  await field.fill("one vantle");
  await field.press("Enter");
  await field.fill("two quell");
  await answer(page, true);
  await page.waitForTimeout(200);
  await expect(field).toHaveValue("two quell");
});

test("a new pattern's own name is not taken while it is saved", async ({
  page,
}) => {
  await open(page);
  await page.getByRole("tab", { name: "Patterns", exact: true }).click();
  await page.getByRole("button", { name: /^(New|Add) Pattern/ }).click();
  const dialog = page.getByRole("dialog");
  const [name, said, typed] = [0, 1, 2].map((n) =>
    dialog.getByRole("textbox").nth(n),
  );
  await name.fill("Zorblatt");
  await said.fill("zorblatt");
  await typed.fill("~");
  const save = dialog.getByRole("button", { name: "Save", exact: true });
  await save.click();
  await page.waitForFunction(() => (window as unknown as Held).__held);
  await expect(name).not.toHaveAttribute("aria-invalid", "true");
  // A second click while the first is on its way saves nothing more.
  await save.click();
  await answer(page, true);
  await expect(dialog).toHaveCount(0);
  await expect(page.getByText("Zorblatt", { exact: true })).toHaveCount(1);
});

test("a new pattern saved twice is added once, then edited", async ({
  page,
}) => {
  await open(page);
  await page.getByRole("tab", { name: "Patterns", exact: true }).click();
  await page.getByRole("button", { name: "Add Pattern", exact: true }).click();
  const dialog = page.getByRole("dialog");
  const fields = dialog.getByRole("textbox");
  await fields.nth(0).fill("Zorblatt");
  await fields.nth(1).fill("zorp");
  await fields.nth(2).fill("~");
  const save = dialog.getByRole("button", { name: "Save", exact: true });
  await save.click();
  await fields.nth(2).fill("~~");
  await save.click();
  await answer(page, true);
  await expect(dialog).toHaveCount(1);
  await save.click();
  await answer(page, true);
  await expect(dialog).toHaveCount(0);
  expect(await written(page, "update_spoken_patterns", "patterns")).toEqual([
    ["{name}@{site}", "~"],
    ["{name}@{site}", "~~"],
  ]);
});

test("a new mark saved twice is added once, then edited", async ({ page }) => {
  await open(page);
  await page.getByRole("tab", { name: "Punctuation" }).click();
  await page.getByRole("button", { name: "Add Mark…" }).click();
  const dialog = page.getByRole("dialog");
  await page.getByPlaceholder("smiley").fill("zorp");
  await page.getByPlaceholder(":)").fill("~");
  await dialog.getByRole("button", { name: "Add", exact: true }).click();
  await page.getByPlaceholder("smiley").fill("quell");
  await page.getByPlaceholder("smiley").press("Enter");
  await answer(page, true);
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await answer(page, true);
  await expect(dialog).toHaveCount(0);
  expect(await written(page, "update_custom_marks", "marks")).toEqual([
    ["~"],
    ["~"],
  ]);
});

test("a failed folder never takes over a newer one", async ({ page }) => {
  await open(page, {
    custom_words: ["Quillon", "Vantle"],
    dictionary_folders: [{ name: "Quell", words: [], collapsed: false }],
  });
  const newFolderFor = async (word: string) => {
    await page.getByRole("checkbox", { name: `Select ${word}` }).check();
    await page.getByRole("button", { name: /Move To/ }).click();
    await page
      .locator("div.fixed > button")
      .filter({ hasText: "New Folder" })
      .click();
  };
  const name = page.getByRole("textbox", { name: "Folder Name" });
  await newFolderFor("Quillon");
  await name.fill("Zorblatt");
  await name.press("Enter");
  await page.getByRole("checkbox", { name: "Select Quillon" }).uncheck();
  await newFolderFor("Vantle");
  await answer(page, false);
  await failed(page);
  await name.fill("Zorp");
  await name.press("Enter");
  await answer(page, true);
  const folders = async () =>
    (await tauriCalls(page))
      .filter((c) => c.cmd === "save_dictionary")
      .map(
        (c) =>
          (
            c.args as {
              edit: {
                folders: { after: { name: string; words: string[] }[] };
              };
            }
          ).edit.folders.after,
      )
      .at(-1)!
      .find((f) => f.name === "Zorp")?.words;
  await expect.poll(folders).toEqual(["Vantle"]);
});

test("a word is said to have moved only once that is saved", async ({
  page,
}) => {
  await open(page, {
    custom_words: ["Quillon"],
    dictionary_folders: [{ name: "Quell", words: [], collapsed: false }],
  });
  const move = async () => {
    await page.getByRole("button", { name: /Move To/ }).click();
    await page
      .locator("div.fixed > button")
      .filter({ hasText: "Quell" })
      .click();
  };
  const moved = page.getByText("Moved Quillon to Quell");
  await page.getByRole("checkbox", { name: "Select Quillon" }).check();
  await move();
  await answer(page, false);
  await failed(page);
  await expect(moved).toHaveCount(0);
  await move();
  await answer(page, true);
  await expect(moved.first()).toBeVisible();
  // It worked, so it doesn't wear the mark of an error.
  const notice = page.locator("[data-notices] > div", { hasText: "Moved" });
  await expect(notice.locator("svg.text-pos")).toBeVisible();
  await expect(notice.locator(".text-error")).toHaveCount(0);
});

test("a word added while another is refused is refused with it", async ({
  page,
}) => {
  await open(page, { custom_words: ["Quillon"] });
  const word = page.getByRole("textbox", { name: "Write As" });
  await word.fill("Zorblatt");
  await word.press("Enter");
  await page.waitForFunction(() => (window as unknown as Held).__held);
  // Another change on top of it, before it is saved.
  await page.getByRole("button", { name: "New Folder", exact: true }).click();
  const name = page.getByRole("textbox", { name: "Folder Name" });
  await name.fill("Vantle");
  await name.press("Enter");
  await answer(page, false);
  await failed(page);
  await expect(name).toHaveValue("Vantle");
  await expect(word).toHaveValue("Zorblatt");
  const writes = (await tauriCalls(page)).filter(
    (c) => c.cmd === "save_dictionary",
  );
  expect(writes).toHaveLength(0);
});

test("a condition typed while a pattern is saved keeps its dialog open", async ({
  page,
}) => {
  await open(page, {
    spoken_patterns: [
      { name: "Vantle", said: "vantle", typed: "~", enabled: true },
    ],
  });
  await page.getByRole("tab", { name: "Patterns", exact: true }).click();
  await page.getByRole("button", { name: "Edit Vantle" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox").first().fill("Zorblatt");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  const chips = dialog.getByPlaceholder("Add a word");
  await chips.fill("quell");
  await answer(page, true);
  await page.waitForTimeout(200);
  await expect(chips).toHaveValue("quell");
});

test("the phrase for a line break can be changed", async ({ page }) => {
  await open(page, {
    custom_marks: [{ said: "zorp", typed: "\n", spacing: "none" }],
  });
  await page.getByRole("tab", { name: "Punctuation" }).click();
  await page
    .locator("div.row-2")
    .filter({ hasText: "zorp" })
    .getByRole("button", { name: "Edit…" })
    .click();
  const dialog = page.getByRole("dialog");
  await dialog.getByPlaceholder("smiley").fill("quell");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await answer(page, true);
  await expect(dialog).toHaveCount(0);
  expect(await written(page, "update_custom_marks", "marks")).toEqual([["\n"]]);
});

test("the built-in New Line keeps its line break when renamed", async ({
  page,
}) => {
  await open(page);
  await page.getByRole("tab", { name: "Punctuation" }).click();
  for (const [name, said, typed] of [
    ["new line", "quell", "\n"],
    ["new paragraph", "zorp", "\n\n"],
  ]) {
    await page
      .getByTestId("builtin-mark")
      .filter({ hasText: name })
      .getByRole("button", { name: "Edit…" })
      .click();
    const dialog = page.getByRole("dialog");
    await dialog.getByRole("textbox").first().fill(said);
    await dialog.getByRole("button", { name: "Save", exact: true }).click();
    await answer(page, true);
    await expect(dialog).toHaveCount(0);
    const sent = (await tauriCalls(page))
      .filter((c) => c.cmd === "update_builtin_mark_edits")
      .at(-1)!.args as { edits: { said: string; typed: string }[] };
    expect(sent.edits.at(-1)).toMatchObject({ said, typed });
  }
});

test("a merge names the entry that takes the phrases over", async ({
  page,
}) => {
  await open(page, {
    custom_words: ["Quillon", "Vantle"],
    word_aliases: [{ word: "Quillon", heard: ["zorp"] }],
  });
  await page.getByRole("button", { name: "Edit Vantle" }).click();
  await page
    .getByRole("textbox", { name: "Heard As" })
    .last()
    .fill("Quillon, quell");
  await page
    .getByRole("button", { name: /^Merge/ })
    .first()
    .click();
  await answer(page, true);
  const merged = async () =>
    (await tauriCalls(page))
      .filter((c) => c.cmd === "save_dictionary")
      .map(
        (c) => (c.args as { edit: { merged_into: string } }).edit.merged_into,
      );
  await expect.poll(merged).toEqual(["Quillon"]);
});

test("a removal that fails leaves the open pattern the one it was", async ({
  page,
}) => {
  const pattern = (name: string) => ({
    name,
    said: name.toLowerCase(),
    typed: name,
    enabled: true,
  });
  await open(page, {
    spoken_patterns: ["Vantle", "Quell", "Zorblatt"].map(pattern),
  });
  await page.getByRole("tab", { name: "Patterns", exact: true }).click();
  await page.getByRole("button", { name: "Edit Vantle" }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Delete" }).click();
  await page.getByRole("button", { name: "Edit Zorblatt" }).click();
  await answer(page, false);
  await failed(page);
  await dialog.getByRole("button", { name: "Delete" }).click();
  await answer(page, true);
  await expect
    .poll(() => written(page, "update_spoken_patterns", "patterns"))
    .toEqual([["Vantle", "Quell"]]);
});

/** Opens the added mark spoken as `said`. */
const editMark = (page: Page, said: string) =>
  page
    .getByText(said, { exact: true })
    .locator("xpath=ancestor::div[@data-row-size][1]")
    .getByRole("button", { name: "Edit…" })
    .click();

test("a removal that fails leaves the open mark the one it was", async ({
  page,
}) => {
  await open(page, {
    custom_marks: ["vantle", "quell", "zorp"].map((said) => ({
      said,
      typed: `<${said}>`,
      spacing: "none",
    })),
  });
  await page.getByRole("tab", { name: "Punctuation" }).click();
  await page
    .getByRole("button", { name: "Remove", exact: true })
    .first()
    .click();
  await editMark(page, "zorp");
  await answer(page, false);
  await failed(page);
  await page.getByPlaceholder("smiley").fill("zorpy");
  await page
    .getByRole("dialog")
    .getByRole("button", { name: "Save", exact: true })
    .click();
  await answer(page, true);
  const said = async () =>
    (await tauriCalls(page))
      .filter((c) => c.cmd === "update_custom_marks")
      .map((c) => (c.args as { marks: { said: string }[] }).marks)
      .map((marks) => marks.map((mark) => mark.said));
  await expect.poll(said).toEqual([["vantle", "quell", "zorpy"]]);
});

test("an example whose write fails while it is open is added by Save", async ({
  page,
}) => {
  await open(page, { spoken_patterns: [] });
  await page.getByRole("tab", { name: "Patterns", exact: true }).click();
  await page.getByRole("button", { name: "Add an Example" }).click();
  await page.getByRole("menuitem").first().click();
  await page.getByRole("button", { name: /^Edit / }).click();
  await answer(page, false);
  await failed(page);
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("textbox").first().fill("Vantle");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await answer(page, true);
  await expect(dialog).toHaveCount(0);
  const names = async () =>
    (await tauriCalls(page))
      .filter((c) => c.cmd === "update_spoken_patterns")
      .map((c) => (c.args as { patterns: { name: string }[] }).patterns)
      .map((patterns) => patterns.map((p) => p.name));
  await expect.poll(names).toEqual([["Vantle"]]);
});

test("a mark whose write fails while it is open again is added by Save", async ({
  page,
}) => {
  await open(page, { custom_marks: [] });
  await page.getByRole("tab", { name: "Punctuation" }).click();
  const dialog = page.getByRole("dialog");
  await page.getByRole("button", { name: /^Add/ }).last().click();
  await page.getByPlaceholder("smiley").fill("zorp");
  await dialog.getByRole("textbox").last().fill("<z>");
  await dialog.getByRole("button", { name: /^(Add|Save)$/ }).click();
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await editMark(page, "zorp");
  await answer(page, false);
  await failed(page);
  await dialog.getByPlaceholder("smiley").fill("quell");
  await dialog.getByRole("button", { name: /^(Add|Save)$/ }).click();
  await answer(page, true);
  await expect(dialog).toHaveCount(0);
  const said = async () =>
    (await tauriCalls(page))
      .filter((c) => c.cmd === "update_custom_marks")
      .map((c) => (c.args as { marks: { said: string }[] }).marks)
      .map((marks) => marks.map((mark) => mark.said));
  await expect.poll(said).toEqual([["quell"]]);
});

test("an edit that keeps the word leaves the folders alone", async ({
  page,
}) => {
  await open(page, {
    custom_words: ["Vantle"],
    dictionary_folders: [
      { name: "Tools", words: ["Vantle"], collapsed: false },
    ],
  });
  await page.getByRole("button", { name: "Edit Vantle" }).click();
  const heard = page.getByRole("textbox", { name: "Heard As" }).last();
  await heard.fill("quell");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await answer(page, true);
  const sent = async () =>
    (await tauriCalls(page))
      .filter((c) => c.cmd === "save_dictionary")
      .map((c) => (c.args as { edit: { folders?: unknown } }).edit.folders)
      .map((folders) => folders ?? null);
  await expect.poll(sent).toEqual([null]);
});
