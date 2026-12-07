import { test, expect, type Page } from "@playwright/test";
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
    (c) => c.cmd === "update_dictionary_folders",
  );
  return (
    calls.at(-1)?.args as {
      folders: {
        name: string;
        collapsed?: boolean;
        icon?: string;
        priority?: string;
      }[];
    }
  ).folders;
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
