import { test, expect, type Page } from "@playwright/test";
import { collectErrors, installTauriMock, tauriCalls } from "./tauriMock";

const DIAGNOSTICS =
  "App version: 9.9.9\nOS: testos 1\nBackend in use: none loaded";

const openAbout = async (page: Page) => {
  await installTauriMock(page, {
    commands: {
      bug_report_diagnostics: DIAGNOSTICS,
      "plugin:opener|open_url": null,
    },
  });
  await page.goto("/");
  await page.locator('p[title="About"]').click();
  await page.getByRole("button", { name: "Report a Bug" }).click();
  return page.getByRole("dialog", { name: "Report a Bug" });
};

const openedUrls = async (page: Page) =>
  (await tauriCalls(page))
    .filter((c) => c.cmd === "plugin:opener|open_url")
    .map((c) => (c.args as { url: string }).url);

test.describe("report a bug", () => {
  test("the About button opens the dialog", async ({ page }) => {
    const errors = collectErrors(page);
    const dialog = await openAbout(page);
    await expect(dialog).toBeVisible();
    await expect(dialog.getByText("What happened?")).toBeVisible();
    await expect(
      dialog.getByText("Diagnostics never include what you dictated."),
    ).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("Continue on GitHub waits for a title", async ({ page }) => {
    const dialog = await openAbout(page);
    const next = dialog.getByRole("button", { name: "Continue on GitHub" });
    await expect(next).toBeDisabled();
    await dialog.getByLabel("Title").fill("Overlay stuck");
    await expect(next).toBeEnabled();
  });

  test("diagnostics are off by default and shown read-only", async ({
    page,
  }) => {
    const dialog = await openAbout(page);
    await expect(
      dialog.getByRole("checkbox", { name: "Include anonymous diagnostics" }),
    ).not.toBeChecked();
    await dialog.getByText("See what's included").click();
    await expect(dialog.locator("pre")).toContainText("App version: 9.9.9");
  });

  test("unchecked, the opened address has no diagnostics", async ({ page }) => {
    const dialog = await openAbout(page);
    await dialog.getByLabel("Title").fill("Overlay stuck");
    await dialog.getByLabel("What happened?").fill("It never went away");
    await dialog.getByRole("button", { name: "Continue on GitHub" }).click();

    const [raw] = await openedUrls(page);
    const url = new URL(raw);
    expect(url.origin + url.pathname).toBe(
      "https://github.com/ghzgod/ghostwriter/issues/new",
    );
    expect(url.searchParams.get("template")).toBe("bug_report.yml");
    expect(url.searchParams.get("title")).toBe("Overlay stuck");
    expect(url.searchParams.get("body")).toContain("It never went away");
    expect(raw).not.toContain("9.9.9");
    expect(url.searchParams.get("body")).not.toContain("Diagnostics");
    await expect(dialog).toBeHidden();
  });

  test("checked, the opened address includes them", async ({ page }) => {
    const dialog = await openAbout(page);
    await dialog.getByLabel("Title").fill("Overlay stuck");
    await dialog
      .getByRole("checkbox", { name: "Include anonymous diagnostics" })
      .check();
    await dialog.getByRole("button", { name: "Continue on GitHub" }).click();

    const [raw] = await openedUrls(page);
    const body = new URL(raw).searchParams.get("body") ?? "";
    expect(body).toContain("## Diagnostics");
    expect(body).toContain("App version: 9.9.9");
    expect(raw.length).toBeLessThan(7000);
  });
});
