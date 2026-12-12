import { test, expect, type Page } from "@playwright/test";
import { installTauriMock, tauriCalls } from "./tauriMock";

const row = (page: Page) =>
  page
    .locator("div", {
      has: page.getByText("Check for Updates", { exact: true }),
    })
    .filter({ has: page.locator("button[aria-expanded]") })
    .last();

const trigger = (page: Page) => row(page).locator("button[aria-expanded]");

test.describe("Check for Updates mode", () => {
  test("shows Automatic by default in General", async ({ page }) => {
    await installTauriMock(page, { settings: { update_checks_enabled: true } });
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "General" })).toBeVisible();
    await expect(trigger(page)).toHaveText("Automatic");
  });

  test("choosing Manual turns off the automatic checks only", async ({
    page,
  }) => {
    await installTauriMock(page, { settings: { update_checks_enabled: true } });
    await page.goto("/");
    await trigger(page).click();
    await page.getByRole("button", { name: "Manual" }).click();

    await expect
      .poll(async () =>
        (await tauriCalls(page)).find(
          (c) => c.cmd === "change_update_checks_automatic_setting",
        ),
      )
      .toEqual({
        cmd: "change_update_checks_automatic_setting",
        args: { enabled: false },
      });
    expect(
      (await tauriCalls(page)).some(
        (c) => c.cmd === "change_update_checks_setting",
      ),
    ).toBe(false);
  });

  test("choosing Never turns update checks off", async ({ page }) => {
    await installTauriMock(page, { settings: { update_checks_enabled: true } });
    await page.goto("/");
    await trigger(page).click();
    await page.getByRole("button", { name: "Never" }).click();

    await expect
      .poll(async () =>
        (await tauriCalls(page)).find(
          (c) => c.cmd === "change_update_checks_setting",
        ),
      )
      .toEqual({
        cmd: "change_update_checks_setting",
        args: { enabled: false },
      });
  });

  test("reads Never when update checks are off", async ({ page }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: false },
    });
    await page.goto("/");
    await expect(trigger(page)).toHaveText("Never");
  });

  test("reads Manual and keeps About's button when automatic is off", async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true, update_checks_automatic: false },
    });
    await page.goto("/");
    await expect(trigger(page)).toHaveText("Manual");
    await page.getByRole("button", { name: "About" }).first().click();
    await expect(
      page
        .getByTestId("software-update")
        .getByRole("button", { name: "Check for Updates" }),
    ).toBeVisible();
    expect(
      (await tauriCalls(page)).some((c) => c.cmd.startsWith("plugin:updater")),
    ).toBe(false);
  });
});
