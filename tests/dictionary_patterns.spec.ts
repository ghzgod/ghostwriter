import { test, expect, type Page } from "./test";
import { EMAIL_PATTERN, installTauriMock, tauriCalls } from "./tauriMock";

const email = EMAIL_PATTERN;

const openPatterns = async (
  page: Page,
  settings: Record<string, unknown> = {},
) => {
  await installTauriMock(page, { settings });
  await page.goto("/");
  await page.locator('p[title="Dictionary"]').click();
  await page.getByRole("tab", { name: "Patterns", exact: true }).click();
};

const saves = async (page: Page) =>
  (await tauriCalls(page))
    .filter((c) => c.cmd === "update_spoken_patterns")
    .map((c) => (c.args as { patterns: unknown[] }).patterns);

/** The open pop-up menu is drawn in a portal, as buttons. */
const menuItem = (page: Page, name: string) =>
  page.locator("div.fixed.z-\\[60\\] > button").filter({ hasText: name });

test.describe("Dictionary patterns", () => {
  test("an empty list says what will appear and offers the examples", async ({
    page,
  }) => {
    await openPatterns(page, { spoken_patterns: [] });
    await expect(
      page.getByText(
        "Patterns you add appear here and run on every dictation.",
      ),
    ).toBeVisible();
    await page.getByRole("button", { name: "Add an Example" }).click();
    await menuItem(page, "Email Address").click();
    await expect.poll(() => saves(page)).toEqual([[email]]);
  });

  test("a pattern row shows its shape and toggles", async ({ page }) => {
    await openPatterns(page, { spoken_patterns: [email] });
    await expect(
      page.getByText("Email Address", { exact: true }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Add an Example" }),
    ).toHaveCount(0);
    await page
      .getByRole("checkbox", { name: "Email Address" })
      .click({ force: true });
    await expect
      .poll(() => saves(page))
      .toEqual([[{ ...email, enabled: false }]]);
  });

  test("editing shows the parts and a live try-it result", async ({ page }) => {
    await openPatterns(page, { spoken_patterns: [email] });
    await page.getByRole("button", { name: "Edit Email Address" }).click();
    const dialog = page.getByRole("dialog");
    await expect(dialog.getByRole("button", { name: "A Name" })).toBeVisible();
    await expect(
      dialog.getByRole("button", { name: "Web Address" }),
    ).toBeVisible();
    await dialog
      .getByPlaceholder("my email is fern dot quill at inkwell dot io")
      .fill("my email is fern dot quill at inkwell dot io");
    await expect(dialog.getByText("fern.quill@inkwell.io")).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Save" })).toBeEnabled();
    // Delete, Cancel and Save stay inside the window.
    const box = await dialog
      .getByRole("button", { name: "Save" })
      .boundingBox();
    const viewport = page.viewportSize();
    expect(box && viewport && box.y + box.height <= viewport.height).toBe(true);
  });

  test("Only When I Mention takes words as chips", async ({ page }) => {
    await openPatterns(page, { spoken_patterns: [email] });
    await page.getByRole("button", { name: "Edit Email Address" }).click();
    const dialog = page.getByRole("dialog");
    const words = dialog.getByRole("textbox", { name: "Only When I Mention" });
    // A chip field is as tall as a text field, empty or holding a row of chips.
    const fieldHeight = async () =>
      (await words.locator("..").boundingBox())!.height;
    const inputHeight = (await dialog
      .getByRole("textbox", { name: "Name" })
      .boundingBox())!.height;
    expect(await fieldHeight()).toBeCloseTo(inputHeight, 0);
    await words.fill("email");
    await words.press("Enter");
    await words.fill("address,");
    await expect(
      dialog.getByRole("button", { name: "Remove email" }),
    ).toBeVisible();
    expect(await fieldHeight()).toBeCloseTo(inputHeight, 0);
    await dialog.getByRole("button", { name: "Remove email" }).click();
    await dialog.getByRole("button", { name: "Save" }).click();
    await expect
      .poll(() => saves(page))
      .toEqual([[{ ...email, only_when: ["address"] }]]);
  });

  test("a new pattern can't reuse a name", async ({ page }) => {
    await openPatterns(page, { spoken_patterns: [email] });
    await page.getByRole("button", { name: "Add Pattern" }).click();
    const dialog = page.getByRole("dialog");
    await dialog.getByPlaceholder("Email Address").fill("email address");
    await expect(
      dialog.getByText("Another pattern has this name."),
    ).toBeVisible();
    await expect(dialog.getByRole("button", { name: "Save" })).toBeDisabled();
  });

  test("delete removes the pattern", async ({ page }) => {
    await openPatterns(page, { spoken_patterns: [email] });
    await page.getByRole("button", { name: "Edit Email Address" }).click();
    await page
      .getByRole("dialog")
      .getByRole("button", { name: "Delete" })
      .click();
    await expect.poll(() => saves(page)).toEqual([[]]);
  });

  test("American spelling is a switch in Automatic Corrections", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.goto("/");
    await page.locator('p[title="Dictionary"]').click();
    await page
      .getByRole("checkbox", { name: "American Spelling" })
      .click({ force: true });
    await expect
      .poll(async () =>
        (await tauriCalls(page))
          .filter((c) => c.cmd === "change_american_spelling_setting")
          .map((c) => c.args),
      )
      .toEqual([{ enabled: false }]);
  });
});
