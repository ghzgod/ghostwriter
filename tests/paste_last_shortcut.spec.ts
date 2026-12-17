import { test, expect, type Page } from "./test";
import { DEFAULT_SETTINGS, installTauriMock, tauriCalls } from "./tauriMock";

const PASTE_LAST = {
  id: "paste_last",
  name: "Paste Last",
  description: "Pastes your last dictation again.",
  default_binding: "",
  current_binding: "",
};

const open = async (
  page: Page,
  pasteLast: Partial<typeof PASTE_LAST> = {},
  commands: Record<string, unknown> = {},
) => {
  await installTauriMock(page, {
    settings: {
      bindings: {
        ...DEFAULT_SETTINGS.bindings,
        paste_last: { ...PASTE_LAST, ...pasteLast },
      },
    },
    commands: {
      change_binding: { success: true, binding: null, error: null },
      ...commands,
    },
  });
  await page.goto("/");
  await page.locator('p[title="General"]').click();
  // The field in the row titled Paste Last Shortcut.
  return page
    .getByText("Paste Last Shortcut", { exact: true })
    .locator("xpath=ancestor::*[.//*[@data-value-control]][1]")
    .locator("[data-value-control]");
};

const bindingsSent = async (page: Page) =>
  (await tauriCalls(page))
    .filter((c) => c.cmd === "change_binding")
    .map((c) => (c.args as { id: string; binding: string }).binding);

test.describe("Paste Last shortcut", () => {
  test("starts unset under the other shortcuts", async ({ page }) => {
    await open(page);
    await expect(page.getByText("Paste Last Shortcut")).toBeVisible();
    await expect(page.getByText("Not set")).toBeVisible();
  });

  test("one press records the keys once", async ({ page }) => {
    const field = await open(page);
    await field.getByRole("button").first().click();
    await page.keyboard.press("F5");
    await expect.poll(() => bindingsSent(page)).toEqual(["f5"]);
  });

  test("two quick presses record a double tap", async ({ page }) => {
    const field = await open(page);
    await field.getByRole("button").first().click();
    await page.keyboard.press("F5");
    await page.keyboard.press("F5");
    await expect.poll(() => bindingsSent(page)).toEqual(["double:f5"]);
  });

  test("a double tap shows its keys once, marked ×2", async ({ page }) => {
    await open(page, { current_binding: "double:f5" });
    const keys = page.locator('[role="img"][aria-label="F5 ×2"]');
    await expect(keys).toBeVisible();
    await expect(keys).toContainText("×2");
  });

  test("keys another shortcut uses are refused by name", async ({ page }) => {
    const field = await open(
      page,
      {},
      {
        change_binding: {
          success: false,
          binding: null,
          error: "in-use:transcribe",
        },
      },
    );
    await field.getByRole("button").first().click();
    await page.keyboard.press("F5");
    // The toast; its twin in the live region is read aloud, not drawn.
    await expect(
      page.getByText("Dictation Shortcut already uses these keys").last(),
    ).toBeVisible();
    // The field goes back to no keys.
    await expect(page.getByText("Not set")).toBeVisible();
  });
});
