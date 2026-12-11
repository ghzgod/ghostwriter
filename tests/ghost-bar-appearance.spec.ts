import { test, expect, type Page } from "@playwright/test";
import {
  collectErrors,
  emitTauriEvent,
  installTauriMock,
  tauriCalls,
  waitForListener,
  type TauriMockOptions,
} from "./tauriMock";

async function openAppearance(page: Page, options: TauriMockOptions = {}) {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, options);
  await page.goto("/");
  await page.getByRole("button", { name: "Appearance" }).first().click();
  await expect(
    page.getByRole("heading", { name: "Ghost Bar", level: 2 }),
  ).toBeVisible();
}

async function showOverlay(page: Page, options: TauriMockOptions = {}) {
  await installTauriMock(page, options);
  await page.goto("/src/overlay/index.html");
  await waitForListener(page, "show-overlay");
  await emitTauriEvent(page, "show-overlay", "recording");
  await expect(page.locator(".scard")).toBeVisible();
}

test.describe("Ghost Bar appearance settings", () => {
  test("picking Paper saves the color", async ({ page }) => {
    const errors = collectErrors(page);
    await openAppearance(page);
    // The App Icon Color row sits on the same page with swatches of its own.
    const barColor = page
      .locator("div.group\\/row", { hasText: "Ghost Bar Color" })
      .first();
    const paper = barColor.getByRole("button", { name: "Paper", exact: true });
    await expect(paper).toHaveAttribute("aria-pressed", "false");
    await expect(
      barColor.getByRole("button", { name: "Graphite", exact: true }),
    ).toHaveAttribute("aria-pressed", "true");
    await expect(
      page.getByRole("slider", { name: "Ghost Bar Opacity" }),
    ).toBeVisible();

    await paper.click();
    const calls = await tauriCalls(page);
    expect(
      calls.filter((c) => c.cmd === "change_overlay_color_setting"),
    ).toEqual([
      { cmd: "change_overlay_color_setting", args: { color: "#f2f2f7" } },
    ]);

    expect(errors).toEqual([]);
  });

  test("the rows are hidden while the bar is off", async ({ page }) => {
    await openAppearance(page, { settings: { overlay_style: "none" } });
    await expect(page.getByText("Ghost Bar Color")).toHaveCount(0);
    await expect(page.getByText("Ghost Bar Opacity")).toHaveCount(0);
  });
});

test.describe("Ghost Bar appearance in the overlay", () => {
  test("a light color at 60 percent gives a translucent card with dark text", async ({
    page,
  }) => {
    await showOverlay(page, {
      settings: { overlay_color: "#f2f2f7", overlay_opacity: 60 },
    });
    const card = page.locator(".scard");
    await expect(card).toHaveCSS(
      "background-color",
      "rgba(242, 242, 247, 0.6)",
    );
    await expect(card).toHaveCSS("color", "rgb(28, 28, 30)");
    await expect(page.locator(".ov-stage")).toHaveClass(/ov-light/);
  });

  test("the defaults draw the same dark card as before", async ({ page }) => {
    await showOverlay(page);
    const card = page.locator(".scard");
    await expect(card).toHaveCSS("background-color", "rgba(28, 28, 30, 0.94)");
    await expect(card).toHaveCSS("color", "rgb(245, 245, 247)");
    await expect(page.locator(".ov-stage")).not.toHaveClass(/ov-light/);
  });

  test("the notch stays solid black whatever was chosen", async ({ page }) => {
    await showOverlay(page, {
      commands: { has_notch: true },
      settings: {
        overlay_position: "notch",
        overlay_color: "#f2f2f7",
        overlay_opacity: 50,
      },
    });
    const card = page.locator(".scard");
    await expect(page.locator(".ov-stage")).toHaveClass(/notch/);
    await expect(card).toHaveCSS("background-color", "rgb(0, 0, 0)");
    await expect(card).toHaveCSS("color", "rgb(245, 245, 247)");
    await expect(page.locator(".ov-stage")).not.toHaveClass(/ov-light/);
  });
});
