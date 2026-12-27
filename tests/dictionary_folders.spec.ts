import { test, expect, type Page } from "./test";
import { installTauriMock, tauriCalls } from "./tauriMock";

const MAC = {
  "plugin:macos-permissions|check_accessibility_permission": true,
  "plugin:macos-permissions|check_microphone_permission": true,
};

const open = async (page: Page, settings: Record<string, unknown> = {}) => {
  await installTauriMock(page, {
    platform: "macos",
    settings,
    commands: MAC,
  });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  await expect(
    page.getByRole("heading", { name: "Dictionary", exact: true }),
  ).toBeVisible();
};

const lastFolders = async (page: Page) => {
  const calls = (await tauriCalls(page)).filter(
    (c) => c.cmd === "save_dictionary",
  );
  return (
    calls.at(-1)?.args as {
      edit: {
        folders: {
          after: {
            name: string;
            collapsed?: boolean;
            icon?: string;
            priority?: string;
          }[];
        };
      };
    }
  ).edit.folders.after;
};

const SETTINGS = {
  custom_words: ["Kubernetes", "Postgres", "Zed"],
  dictionary_folders: [
    { name: "Tech", words: ["Kubernetes"], collapsed: false, priority: "high" },
    { name: "Data", words: ["Postgres"], collapsed: true },
  ],
};

const folder = (page: Page, name: string) =>
  page.locator(`[data-folder="${name}"]`);

test.describe("Dictionary: folders", () => {
  test("expand all and collapse all toggle every folder", async ({ page }) => {
    await open(page, SETTINGS);
    const expandAll = page.getByRole("button", { name: "Expand All Folders" });
    await expect(expandAll).toBeVisible();
    await expandAll.click();
    expect((await lastFolders(page)).map((f) => f.collapsed)).toEqual([
      false,
      false,
    ]);
    const collapseAll = page.getByRole("button", {
      name: "Collapse All Folders",
    });
    await expect(collapseAll).toBeVisible();
    await expect(expandAll).toHaveCount(0);
    await collapseAll.click();
    expect((await lastFolders(page)).map((f) => f.collapsed)).toEqual([
      true,
      true,
    ]);
    await expect(
      page.getByRole("button", { name: "Expand All Folders" }),
    ).toBeVisible();
  });

  test("no bulk button without folders", async ({ page }) => {
    await open(page, { custom_words: ["Zed"] });
    await expect(
      page.getByRole("button", { name: /All Folders$/ }),
    ).toHaveCount(0);
  });

  test("the pencil opens the name field and Enter renames", async ({
    page,
  }) => {
    await open(page, SETTINGS);
    await page.getByRole("button", { name: "Rename Tech" }).click();
    const input = page.getByRole("textbox", { name: "Folder Name" });
    await expect(input).toBeVisible();
    await input.fill("Platform");
    await input.press("Enter");
    expect((await lastFolders(page)).map((f) => f.name)).toEqual([
      "Platform",
      "Data",
    ]);
    await expect(folder(page, "Platform")).toBeVisible();
  });

  test("picking an icon shows it and saves it; the folder cell clears it", async ({
    page,
  }) => {
    await open(page, SETTINGS);
    const button = page.getByRole("button", {
      name: "Choose an icon for Tech",
    });
    await expect(button.locator("svg")).toHaveCount(1);
    await button.click();
    const dialog = page.getByRole("dialog", {
      name: "Choose an icon for Tech",
    });
    await expect(dialog.getByRole("option")).toHaveCount(40);
    await expect(
      dialog.getByRole("option", { name: "Folder" }),
    ).toHaveAttribute("aria-selected", "true");
    await dialog.getByRole("option", { name: "Rocket" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(button).toBeFocused();
    await expect(button.locator("svg")).toHaveCount(0);
    await expect(button).toHaveText("🚀");
    expect((await lastFolders(page))[0].icon).toBe("🚀");

    await button.click();
    await expect(
      page.getByRole("dialog").getByRole("option", { name: "Rocket" }),
    ).toHaveAttribute("aria-selected", "true");
    await page
      .getByRole("dialog")
      .getByRole("option", { name: "Folder" })
      .click();
    await expect(button.locator("svg")).toHaveCount(1);
    expect((await lastFolders(page))[0]).not.toHaveProperty("icon");
  });

  test("the picker moves with arrow keys and closes on Escape", async ({
    page,
  }) => {
    await open(page, SETTINGS);
    const button = page.getByRole("button", {
      name: "Choose an icon for Tech",
    });
    await button.click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("option", { name: "Folder" })).toBeFocused();
    await page.keyboard.press("ArrowRight");
    await expect(
      dialog.getByRole("option", { name: "Briefcase" }),
    ).toBeFocused();
    await page.keyboard.press("ArrowDown");
    await expect(
      dialog.getByRole("option", { name: "Money Bag" }),
    ).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
    await expect(button).toBeFocused();
  });

  for (const name of ["Tech", "Data"]) {
    test(`folder row columns line up with word rows (${name})`, async ({
      page,
    }) => {
      await open(page, SETTINGS);
      await page.getByRole("button", { name: "Expand All Folders" }).click();
      const left = async (label: string | RegExp) =>
        page
          .getByRole("button", { name: label })
          .first()
          .evaluate((el) => el.getBoundingClientRect().left);
      const word = name === "Tech" ? "Kubernetes" : "Postgres";
      const wordMove = await left(new RegExp(`^Move ${word} to a folder`));
      const wordEdit = await left(new RegExp(`^Edit ${word} `));
      const wordDelete = await left(`Delete ${word}`);
      const within = (label: string | RegExp) =>
        folder(page, name)
          .getByRole("button", { name: label })
          .evaluate((el) => el.getBoundingClientRect().left);
      const priority = await within(`Set default priority for ${name}`);
      const rename = await within(`Rename ${name}`);
      const remove = await within(`Delete folder ${name}`);
      expect(Math.abs(priority - wordMove)).toBeLessThanOrEqual(0.5);
      expect(Math.abs(rename - wordEdit)).toBeLessThanOrEqual(0.5);
      expect(Math.abs(remove - wordDelete)).toBeLessThanOrEqual(0.5);
    });
  }
});

test.describe("Dictionary: folder rows share the word rows' columns", () => {
  /** Left edge of an element's text, or of an input's text. */
  const textStart = (page: Page, selector: string, text?: string) =>
    page.evaluate(
      ([sel, txt]) => {
        const els = [...document.querySelectorAll(sel)];
        const el = txt
          ? els.find((e) => e.textContent?.trim() === txt)
          : els[0];
        if (!el) return null;
        if (el instanceof HTMLInputElement) {
          const s = getComputedStyle(el);
          return (
            el.getBoundingClientRect().left +
            parseFloat(s.paddingLeft) +
            parseFloat(s.borderLeftWidth)
          );
        }
        const range = document.createRange();
        range.selectNodeContents(el);
        return range.getBoundingClientRect().left;
      },
      [selector, text] as const,
    );
  const centre = async (page: Page, selector: string) => {
    const b = (await page.locator(selector).first().boundingBox())!;
    return { left: b.x, mid: b.x + b.width / 2 };
  };
  const near = (a: number | null, b: number | null) =>
    expect(Math.abs((a ?? NaN) - (b ?? NaN))).toBeLessThanOrEqual(1);

  test("chevron over the checkbox, icon over the bars, name over the word", async ({
    page,
  }) => {
    await open(page, {
      custom_words: ["Kubernetes", "Zed"],
      dictionary_folders: [
        { name: "Data", icon: "🤖", words: ["Zed"], collapsed: true },
      ],
    });
    const word = "div[data-movable]:not([data-folder] *)";
    const box = await centre(page, `${word} input[type=checkbox]`);
    const bars = await centre(page, `${word} button[aria-expanded]`);
    const text = await textStart(page, "div[data-movable] *", "Kubernetes");

    const header = '[data-folder="Data"]';
    near(
      (await centre(page, `${header} button[aria-expanded]`)).left,
      box.left,
    );
    near(
      (await centre(page, `${header} button[aria-label*="icon" i]`)).mid,
      bars.mid,
    );
    near(await textStart(page, `${header} span`, "Data"), text);

    // The row for naming a new folder uses the same columns.
    await page.getByRole("button", { name: "New Folder", exact: true }).click();
    const field = page.getByRole("textbox", { name: "Folder Name" });
    const glyph = field.locator("xpath=..").locator("svg").first();
    const g = (await glyph.boundingBox())!;
    near(g.x + g.width / 2, bars.mid);
    near(await textStart(page, 'input[aria-label="Folder Name"]'), text);
  });
});
