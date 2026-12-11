import { test, expect, type Page } from "@playwright/test";
import { installTauriMock, tauriCalls } from "./tauriMock";

const open = async (page: Page, settings: Record<string, unknown> = {}) => {
  await installTauriMock(page, { settings });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  await expect(
    page.getByRole("heading", { name: "Dictionary", exact: true }),
  ).toBeVisible();
};

const calls = async (page: Page, cmd: string) =>
  (await tauriCalls(page)).filter((c) => c.cmd === cmd).map((c) => c.args);

test.describe("Quote What People Say", () => {
  test("is on by default, in Spoken Punctuation under Say punctuation", async ({
    page,
  }) => {
    await open(page);
    const quote = page.getByRole("checkbox", { name: "Quote What People Say" });
    await expect(quote).toBeChecked();
    await expect(
      page.getByText(
        "Puts quote marks around words you repeat from someone, like: and say, “Hey, can I have some money?”",
      ),
    ).toBeVisible();

    const say = await page.getByText("Say punctuation").boundingBox();
    const title = await page
      .getByText("Quote What People Say", { exact: true })
      .boundingBox();
    expect(say && title && title.y > say.y).toBe(true);
  });

  test("turning it off writes the setting", async ({ page }) => {
    await open(page);
    await page
      .getByRole("checkbox", { name: "Quote What People Say" })
      .click({ force: true });
    await expect
      .poll(() => calls(page, "change_quote_direct_speech_setting"))
      .toEqual([{ enabled: false }]);
  });

  test("reads off when the saved setting is off", async ({ page }) => {
    await open(page, { quote_direct_speech: false });
    await expect(
      page.getByRole("checkbox", { name: "Quote What People Say" }),
    ).not.toBeChecked();
  });
});

test.describe("Choose Names by Context", () => {
  test("is on by default, under Fix Close Matches", async ({ page }) => {
    await open(page);
    const names = page.getByRole("checkbox", {
      name: "Choose Names by Context",
    });
    await expect(names).toBeChecked();
    await expect(
      page.getByText(
        "When one of your names sounds like an everyday word, like Will and will, the words around it decide which one is written",
      ),
    ).toBeVisible();

    const close = await page
      .getByText("Fix Close Matches", { exact: true })
      .boundingBox();
    const title = await page
      .getByText("Choose Names by Context", { exact: true })
      .boundingBox();
    expect(close && title && title.y > close.y).toBe(true);
  });

  test("turning it off writes the setting", async ({ page }) => {
    await open(page);
    await page
      .getByRole("checkbox", { name: "Choose Names by Context" })
      .click({ force: true });
    await expect
      .poll(() => calls(page, "change_names_by_context_setting"))
      .toEqual([{ enabled: false }]);
  });

  test("reads off when the saved setting is off", async ({ page }) => {
    await open(page, { names_by_context: false });
    await expect(
      page.getByRole("checkbox", { name: "Choose Names by Context" }),
    ).not.toBeChecked();
  });
});
