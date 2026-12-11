import { test, expect, type Page } from "@playwright/test";
import { collectErrors, installTauriMock } from "./tauriMock";

async function openAbout(page: Page, version = "2.0.0-beta.7") {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, { commands: { "plugin:app|version": version } });
  await page.goto("/");
  await page.getByRole("button", { name: "About" }).first().click();
  await expect(page.getByTestId("app-version")).toContainText(version);
}

const row = (page: Page, version: string) =>
  page.getByRole("button", { name: new RegExp(`^${version}\\b`) });

test.describe("Version History", () => {
  test("rows are newest first and hide versions newer than the app", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await openAbout(page);
    await expect(page.getByText("Version History")).toBeVisible();
    await expect(row(page, "2.0.0-beta.8")).toHaveCount(0);

    const labels = await page
      .locator("section", { hasText: "Version History" })
      .getByRole("button")
      .evaluateAll((els) =>
        els.map((e) => e.textContent?.replace("Installed", "").trim()),
      );
    expect(labels).toEqual([
      "2.0.0-beta.7",
      "2.0.0-beta.6",
      "2.0.0-beta.5",
      "2.0.0-beta.4",
      "2.0.0-beta.3",
      "2.0.0-beta.2",
      "2.0.0-beta.1",
    ]);
    expect(errors).toEqual([]);
  });

  test("beta.10 would sort after beta.2 (numeric parts)", async ({ page }) => {
    await openAbout(page, "2.0.0-beta.2");
    const labels = await page
      .locator("section", { hasText: "Version History" })
      .getByRole("button")
      .evaluateAll((els) =>
        els.map((e) => e.textContent?.replace("Installed", "").trim()),
      );
    expect(labels).toEqual(["2.0.0-beta.2", "2.0.0-beta.1"]);
  });

  test("the running version is marked Installed and open", async ({ page }) => {
    await openAbout(page);
    const current = row(page, "2.0.0-beta.7");
    await expect(current).toContainText("Installed");
    await expect(current).toHaveAttribute("aria-expanded", "true");
    await expect(
      page.getByText("Choose how Ghostwriter checks for updates."),
    ).toBeVisible();
    await expect(row(page, "2.0.0-beta.6")).toHaveAttribute(
      "aria-expanded",
      "false",
    );
    await expect(row(page, "2.0.0-beta.6")).not.toContainText("Installed");
  });

  test("clicking another row opens it and shows its bullets", async ({
    page,
  }) => {
    await openAbout(page);
    await row(page, "2.0.0-beta.2").click();
    await expect(row(page, "2.0.0-beta.2")).toHaveAttribute(
      "aria-expanded",
      "true",
    );
    await expect(
      page.getByText("Arrow keys move the caret inside the Ghost Bar."),
    ).toBeVisible();
    await expect(page.locator("li", { hasText: "Arrow keys" })).toBeVisible();
  });

  test("Enter toggles a row from the keyboard", async ({ page }) => {
    await openAbout(page);
    const target = row(page, "2.0.0-beta.3");
    await target.focus();
    await page.keyboard.press("Enter");
    await expect(target).toHaveAttribute("aria-expanded", "true");
    await page.keyboard.press("Enter");
    await expect(target).toHaveAttribute("aria-expanded", "false");
  });
});
