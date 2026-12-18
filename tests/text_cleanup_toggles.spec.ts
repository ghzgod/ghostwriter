import { test, expect, rowInfo, type Page } from "./test";
import { installTauriMock, tauriCalls } from "./tauriMock";

const open = async (
  page: Page,
  settings: Record<string, unknown> = {},
  tab?: string,
) => {
  await installTauriMock(page, { settings });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  await expect(
    page.getByRole("heading", { name: "Dictionary", exact: true }),
  ).toBeVisible();
  if (tab) await page.getByRole("tab", { name: tab }).click();
};

const calls = async (page: Page, cmd: string) =>
  (await tauriCalls(page)).filter((c) => c.cmd === cmd).map((c) => c.args);

test.describe("Quote what people say", () => {
  test("is on by default, in Spoken Punctuation under Say punctuation", async ({
    page,
  }) => {
    await open(page, {}, "Punctuation");
    const quote = page.getByRole("checkbox", { name: "Quote what people say" });
    await expect(quote).toBeChecked();
    await expect(await rowInfo(page, "Quote what people say")).toHaveText(
      "Puts quote marks around words you repeat from someone, like: and say, “Hey, can I have some money?”",
    );

    const say = await page.getByText("Say punctuation").boundingBox();
    const title = await page
      .getByText("Quote what people say", { exact: true })
      .boundingBox();
    expect(say && title && title.y > say.y).toBe(true);
  });

  test("turning it off writes the setting", async ({ page }) => {
    await open(page, {}, "Punctuation");
    await page
      .getByRole("checkbox", { name: "Quote what people say" })
      .click({ force: true });
    await expect
      .poll(() => calls(page, "change_quote_direct_speech_setting"))
      .toEqual([{ enabled: false }]);
  });

  test("reads off when the saved setting is off", async ({ page }) => {
    await open(page, { quote_direct_speech: false }, "Punctuation");
    await expect(
      page.getByRole("checkbox", { name: "Quote what people say" }),
    ).not.toBeChecked();
  });
});

test.describe("Choose names by context", () => {
  test("is on by default, under Fix Close Matches", async ({ page }) => {
    await open(page);
    const names = page.getByRole("checkbox", {
      name: "Choose names by context",
    });
    await expect(names).toBeChecked();
    await expect(await rowInfo(page, "Choose names by context")).toHaveText(
      "When one of your names sounds like an everyday word, like Will and will, the words around it decide which one is written",
    );

    const close = await page
      .getByText("Fix Close Matches", { exact: true })
      .boundingBox();
    const title = await page
      .getByText("Choose names by context", { exact: true })
      .boundingBox();
    expect(close && title && title.y > close.y).toBe(true);
  });

  test("turning it off writes the setting", async ({ page }) => {
    await open(page);
    await page
      .getByRole("checkbox", { name: "Choose names by context" })
      .click({ force: true });
    await expect
      .poll(() => calls(page, "change_names_by_context_setting"))
      .toEqual([{ enabled: false }]);
  });

  test("reads off when the saved setting is off", async ({ page }) => {
    await open(page, { names_by_context: false });
    await expect(
      page.getByRole("checkbox", { name: "Choose names by context" }),
    ).not.toBeChecked();
  });
});
