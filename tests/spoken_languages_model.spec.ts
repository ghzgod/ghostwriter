import { test, expect, type Page } from "./test";
import { installModelApp, speechModels } from "./modelFixtures";
import { collectErrors, tauriCalls } from "./tauriMock";

// The model in use transcribes English, Spanish and German only.
const models = () =>
  speechModels().map((m) => ({
    ...m,
    supported_languages: ["en", "es", "de"],
  }));
const modelName = () => models()[0].name;

const open = async (page: Page, spoken: string[] = ["en-US"]) => {
  await page.setViewportSize({ width: 1100, height: 900 });
  await installModelApp(page, {
    settings: { spoken_languages: spoken },
    commands: { get_available_models: models() },
  });
  await page.goto("/");
};

const languageRow = (page: Page, code: string) =>
  page.locator(`button:has(span[lang="${code}"])`);

const openMenu = async (page: Page) => {
  await page.getByRole("button", { name: "Add a Language" }).click();
  await expect(page.getByPlaceholder("Search languages")).toBeVisible();
};

test.describe("Languages You Speak and the current model", () => {
  test("a language the model can't transcribe is disabled, the rest can be added", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await open(page);
    await openMenu(page);

    const ja = languageRow(page, "ja");
    await expect(ja).toBeDisabled();
    await expect(ja).toHaveAttribute(
      "title",
      `${modelName()} can't transcribe this. Pick a model for it on the Models page.`,
    );
    await expect(ja).toHaveCSS("cursor", "default");

    const es = languageRow(page, "es");
    await expect(es).toBeEnabled();
    await expect(es).not.toHaveAttribute("title", /.+/);

    // Pressing the disabled row adds nothing.
    await ja.evaluate((el) => (el as HTMLButtonElement).click());
    await expect(
      page.getByRole("button", { name: "Remove Japanese" }),
    ).toHaveCount(0);

    await es.click();
    await expect(
      page.getByRole("button", { name: "Remove Spanish" }),
    ).toHaveCount(1);
    expect(errors).toEqual([]);
  });

  test("English (UK) takes the place of English (US), with its own flag", async ({
    page,
  }) => {
    await open(page, ["en-US", "es"]);
    await expect(
      page.getByRole("button", { name: "Remove English (US)" }),
    ).toHaveCount(1);
    await openMenu(page);
    await page.getByPlaceholder("Search languages").fill("british");
    const uk = languageRow(page, "en-GB");
    await expect(uk).toContainText("English (UK)");
    await expect(uk.locator("svg")).toHaveCount(1);
    await uk.click();
    await expect(
      page.getByRole("button", { name: "Remove English (UK)" }),
    ).toHaveCount(1);
    await expect(
      page.getByRole("button", { name: "Remove English (US)" }),
    ).toHaveCount(0);
    await expect
      .poll(async () =>
        (await tauriCalls(page))
          .filter((c) => c.cmd === "change_spoken_languages_setting")
          .map((c) => c.args),
      )
      .toEqual([{ languages: ["en-GB", "es"] }]);
  });

  test("Enter on an unsupported search adds nothing", async ({ page }) => {
    await open(page);
    await openMenu(page);
    const search = page.getByPlaceholder("Search languages");
    await search.fill("ja");
    await search.press("Enter");
    await expect(
      page.getByRole("button", { name: "Remove Japanese" }),
    ).toHaveCount(0);
    // The query is kept: nothing was added.
    await expect(search).toHaveValue("ja");

    // A supported one still takes Enter.
    await search.fill("span");
    await search.press("Enter");
    await expect(
      page.getByRole("button", { name: "Remove Spanish" }),
    ).toHaveCount(1);
  });

  test("a picked language the model can't transcribe stays, says so, and can be removed", async ({
    page,
  }) => {
    await open(page, ["en-US", "ja"]);
    await expect(
      page.getByText(`${modelName()} can't transcribe Japanese.`, {
        exact: true,
      }),
    ).toBeVisible();

    await openMenu(page);
    // Picked rows stay enabled so they can be unticked.
    await expect(languageRow(page, "ja")).toBeEnabled();

    await page.getByRole("button", { name: "Remove Japanese" }).first().click();
    await expect(
      page.getByRole("button", { name: "Remove Japanese" }),
    ).toHaveCount(0);
    await expect(page.getByText(/can't transcribe Japanese/)).toHaveCount(0);
  });

  test("the Models page score menu still offers Japanese", async ({ page }) => {
    await open(page);
    await page.locator('p[title="Models"]').click();
    await page.getByRole("button", { name: "English (US)" }).click();
    await page.getByText("Add Language", { exact: true }).click();
    await expect(page.getByPlaceholder("Search languages")).toBeVisible();
    const ja = languageRow(page, "ja");
    await expect(ja).toBeEnabled();
    await expect(ja).not.toHaveAttribute("title", /.+/);
  });
});
