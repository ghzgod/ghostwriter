import { test, expect, type Page } from "./test";
import { installTauriMock, tauriCalls } from "./tauriMock";

const MAC = {
  "plugin:macos-permissions|check_accessibility_permission": true,
  "plugin:macos-permissions|check_microphone_permission": true,
};

const SETTINGS = {
  custom_words: ["Kubernetes", "Zed"],
  dictionary_folders: [
    { name: "Tech", words: ["Kubernetes"], collapsed: false },
    { name: "Data", words: [], collapsed: false },
  ],
};

const open = async (page: Page, settings: Record<string, unknown>) => {
  await installTauriMock(page, { platform: "macos", settings, commands: MAC });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  await expect(
    page.getByRole("heading", { name: "Dictionary", exact: true }),
  ).toBeVisible();
};

/** The open drop-down menu, drawn at the end of the page. */
const menu = (page: Page) => page.locator("body > div.fixed").last();

test.describe("Dictionary: editing a word", () => {
  for (const word of ["Zed", "Kubernetes"]) {
    test(`the fields for ${word} drop down below its row, lined up with the word`, async ({
      page,
    }) => {
      await open(page, SETTINGS);
      const wordText = page.locator("span.truncate", { hasText: word }).first();
      const before = await wordText.evaluate(
        (el) => el.getBoundingClientRect().left,
      );
      await page
        .getByRole("button", {
          name: `Edit ${word} or add what it is heard as`,
        })
        .click();

      const editing = page.locator("[data-editing]");
      await expect(editing).toHaveCount(1);
      // The row stays where it was, with the word in place.
      await expect(
        editing.locator("span.truncate", { hasText: word }),
      ).toBeVisible();
      expect(
        await editing
          .locator("span.truncate", { hasText: word })
          .evaluate((el) => el.getBoundingClientRect().left),
      ).toBeCloseTo(before, 0);

      // It opens from nothing, with a transition, to its full height.
      const drop = editing.locator("[data-drop-down]");
      expect(
        await drop.evaluate((el) => getComputedStyle(el).transitionDuration),
      ).toContain("0.2s");
      await expect(drop).toHaveAttribute("data-drop-down", "open");
      await page.waitForTimeout(300);

      const heard = editing.getByRole("textbox").first();
      const fieldLeft = await heard.evaluate(
        (el) => el.getBoundingClientRect().left,
      );
      expect(Math.abs(fieldLeft - before)).toBeLessThanOrEqual(1);
      const fieldBox = await heard.boundingBox();
      const rowBox = await editing
        .locator("span.truncate", { hasText: word })
        .boundingBox();
      expect(fieldBox!.y).toBeGreaterThan(rowBox!.y + rowBox!.height);

      // The pencil closes it again.
      await page
        .getByRole("button", {
          name: `Edit ${word} or add what it is heard as`,
        })
        .click();
      await expect(page.locator("[data-editing]")).toHaveCount(0);
    });
  }
});

test.describe("Dictionary: replacing by context", () => {
  test("the editor takes no input while its edit is being saved", async ({
    page,
  }) => {
    await open(page, SETTINGS);
    // Each save waits until it is answered, as a slow disk does.
    await page.evaluate(() => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (cmd: string, args?: unknown) => Promise<unknown>;
        };
        __answerSave: (ok: boolean) => void;
      };
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
        if (cmd === "save_dictionary")
          await new Promise<void>((done, fail) => {
            w.__answerSave = (ok) => (ok ? done() : fail("disk full"));
          });
        return invoke(cmd, args);
      };
    });
    const answer = (ok: boolean) =>
      page.evaluate(
        (ok) =>
          (
            window as unknown as { __answerSave: (ok: boolean) => void }
          ).__answerSave(ok),
        ok,
      );
    await page
      .getByRole("button", { name: "Edit Zed or add what it is heard as" })
      .click();
    const editing = page.locator("[data-editing]");
    const heard = editing.getByRole("textbox").first();
    await heard.fill("zedd");
    const fields = editing.locator("fieldset").locator("input, button");
    const save = editing.getByRole("button", { name: "Save", exact: true });

    const allDisabled = () =>
      fields.evaluateAll((all) => all.every((el) => el.matches(":disabled")));
    // Save moves while the editor opens, and a press that ends off it is lost.
    await expect
      .poll(() =>
        editing.evaluate((el) => el.getAnimations({ subtree: true }).length),
      )
      .toBe(0);
    await save.click();
    await expect(heard).toBeDisabled();
    expect(await allDisabled()).toBe(true);
    await answer(false);
    await expect(heard).toBeEnabled();
    await expect(save).toBeEnabled();
    await expect(heard).toHaveValue("zedd");

    await save.click();
    await expect(heard).toBeDisabled();
    await answer(true);
    await expect(editing).toHaveCount(0);
  });

  test("By Context is a choice beside Always, and the row says so", async ({
    page,
  }) => {
    await open(page, {
      custom_words: ["Ghostwriter"],
      word_aliases: [
        { word: "Ghostwriter", heard: ["coast writer"], replace: "always" },
      ],
      dictionary_folders: [],
    });
    await page
      .getByRole("button", {
        name: "Edit Ghostwriter or add what it is heard as",
      })
      .click();
    await page
      .getByRole("group", { name: "When to Replace" })
      .getByRole("button")
      .click();
    const choice = menu(page).getByRole("option", { name: /^By Context/ });
    await expect(choice).toContainText("When the sentence has a context word");
    await choice.click();
    await page.getByRole("button", { name: "Save", exact: true }).click();

    const aliases = (await tauriCalls(page))
      .filter((c) => c.cmd === "save_dictionary")
      .at(-1)?.args as {
      edit: { aliases: { after: { word: string; replace: string }[] } };
    };
    expect(aliases.edit.aliases.after).toEqual([
      expect.objectContaining({ word: "Ghostwriter", replace: "by_context" }),
    ]);
    await expect(
      page.getByText("Heard as “coast writer”, replaced by context"),
    ).toBeVisible();
  });
});

test.describe("Dictionary: adding into a folder", () => {
  test("a word added with a folder picked goes into it, and the pick stays", async ({
    page,
  }) => {
    await open(page, SETTINGS);
    const picker = page.getByRole("button", { name: "Add to Folder" });
    await picker.click();
    await menu(page).getByRole("option", { name: "Tech", exact: true }).click();
    await expect(
      page.getByRole("button", { name: "Add to Tech" }),
    ).toBeVisible();

    const write = page.getByLabel("Write As").first();
    await write.fill("Grafana");
    await page.getByRole("button", { name: "Add", exact: true }).click();

    const folders = (await tauriCalls(page))
      .filter((c) => c.cmd === "save_dictionary")
      .at(-1)?.args as {
      edit: { folders: { after: { name: string; words: string[] }[] } };
    };
    expect(
      folders.edit.folders.after.find((f) => f.name === "Tech")?.words,
    ).toContain("Grafana");
    await expect(
      page.getByRole("button", { name: "Add to Tech" }),
    ).toBeVisible();
  });

  test("with no folders there is no picker", async ({ page }) => {
    await open(page, { custom_words: ["Zed"], dictionary_folders: [] });
    await expect(
      page.getByRole("button", { name: "Add to Folder" }),
    ).toHaveCount(0);
  });
});

test.describe("Shortcut keycaps", () => {
  for (const scheme of ["dark", "light"] as const) {
    test(`are grey keys with text-colored labels in ${scheme} mode`, async ({
      page,
    }) => {
      await page.emulateMedia({ colorScheme: scheme });
      await installTauriMock(page, { platform: "macos", commands: MAC });
      await page.goto("/");
      await page.locator('p[title="General"]').click();
      const key = page
        .locator('[data-value-control] [role="img"] > span')
        .first();
      await expect(key).toBeVisible();
      const look = await key.evaluate((el) => {
        const s = getComputedStyle(el);
        const root = getComputedStyle(document.documentElement);
        const probe = document.createElement("span");
        document.body.append(probe);
        const resolve = (v: string) => {
          probe.style.color = v;
          const c = getComputedStyle(probe).color;
          return c;
        };
        const out = {
          bg: s.backgroundColor,
          border: s.borderTopColor,
          color: s.color,
          key: resolve(root.getPropertyValue("--key")),
          text: resolve(root.getPropertyValue("--text")),
        };
        probe.remove();
        return out;
      });
      expect(look.bg).toBe(look.key);
      expect(look.color).toBe(look.text);
      // The old keys drew their outline in the text color.
      expect(look.border).not.toBe(look.text);
    });
  }
});
