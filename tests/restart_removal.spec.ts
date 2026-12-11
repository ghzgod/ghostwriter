import { test, expect, type Page } from "@playwright/test";
import { installTauriMock, tauriCalls } from "./tauriMock";

const sidebarItem = (page: Page, label: string) =>
  page.locator(`p[title="${label}"]`);

// The Remove Restarts row sits on the Dictionary page, right under filler words.
const row = (page: Page) =>
  page
    .locator("div", { has: page.getByText("Remove Restarts", { exact: true }) })
    .filter({ has: page.locator("button[aria-expanded]") })
    .last();

test.describe("Remove Restarts", () => {
  test("shows Clear Restarts by default, under Remove filler words", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.goto("/");
    await sidebarItem(page, "Dictionary").click();

    const trigger = row(page).locator("button[aria-expanded]");
    await expect(trigger).toHaveText("Clear Restarts");

    const filler = await page.getByText("Remove filler words").boundingBox();
    const restarts = await page
      .getByText("Remove Restarts", { exact: true })
      .boundingBox();
    expect(filler && restarts && restarts.y > filler.y).toBe(true);
  });

  test("choosing All Restarts sends thorough to the backend", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.goto("/");
    await sidebarItem(page, "Dictionary").click();

    await row(page).locator("button[aria-expanded]").click();
    await page.getByRole("button", { name: "All Restarts" }).click();

    await expect
      .poll(async () =>
        (await tauriCalls(page)).find(
          (c) => c.cmd === "change_restart_removal_setting",
        ),
      )
      .toEqual({
        cmd: "change_restart_removal_setting",
        args: { mode: "thorough" },
      });
  });

  test("reads Off when the saved setting is off", async ({ page }) => {
    await installTauriMock(page, { settings: { restart_removal: "off" } });
    await page.goto("/");
    await sidebarItem(page, "Dictionary").click();
    await expect(row(page).locator("button[aria-expanded]")).toHaveText("Off");
  });
});
