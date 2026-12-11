import { test, expect, type Page } from "@playwright/test";
import {
  collectErrors,
  installTauriMock,
  tauriCalls,
  type TauriMockOptions,
} from "./tauriMock";

const MAC_COMMANDS = {
  "plugin:macos-permissions|check_accessibility_permission": true,
  "plugin:macos-permissions|check_microphone_permission": true,
};

const iconSwatch = (page: Page, name: string) =>
  page
    .getByRole("group", { name: "App Icon" })
    .getByRole("button", { name, exact: true });

async function openAppearance(page: Page, options: TauriMockOptions = {}) {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, options);
  await page.goto("/");
  await page.getByRole("button", { name: "Appearance" }).first().click();
  await expect(page.getByText("App Icon", { exact: true })).toBeVisible();
}

async function openAbout(page: Page) {
  await page.getByRole("button", { name: "About" }).first().click();
  await expect(
    page.locator("svg rect[fill='var(--icon-tile)']").first(),
  ).toBeVisible();
}

test.describe("App Icon color", () => {
  test("clicking a swatch saves that color", async ({ page }) => {
    const errors = collectErrors(page);
    await openAppearance(page);
    await expect(iconSwatch(page, "Graphite")).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await iconSwatch(page, "Forest").click();
    const calls = await tauriCalls(page);
    expect(
      calls.filter((c) => c.cmd === "change_app_icon_color_setting"),
    ).toEqual([
      { cmd: "change_app_icon_color_setting", args: { color: "#1b3326" } },
    ]);
    expect(errors).toEqual([]);
  });

  test("the About icon tile takes the picked color", async ({ page }) => {
    await openAppearance(page, { settings: { app_icon_color: "#1b3326" } });
    await openAbout(page);
    const tile = page.locator("svg rect[fill='var(--icon-tile)']").first();
    await expect(tile).toHaveCSS("fill", "rgb(27, 51, 38)");
  });

  test("the About icon tile is graphite by default", async ({ page }) => {
    await openAppearance(page);
    await openAbout(page);
    const tile = page.locator("svg rect[fill='var(--icon-tile)']").first();
    await expect(tile).toHaveCSS("fill", "rgb(44, 44, 46)");
  });

  test("on macOS a custom color sends PNG bytes to the Dock", async ({
    page,
  }) => {
    await openAppearance(page, {
      platform: "macos",
      commands: MAC_COMMANDS,
      settings: { app_icon_color: "#1b3326" },
    });
    await expect
      .poll(
        async () =>
          (await tauriCalls(page)).filter((c) => c.cmd === "set_app_icon")
            .length,
      )
      .toBeGreaterThan(0);
    const call = (await tauriCalls(page)).find((c) => c.cmd === "set_app_icon");
    const png = (call?.args as { png: number[] }).png;
    expect(png.slice(0, 8)).toEqual([
      0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a,
    ]);
    expect(png.length).toBeGreaterThan(1000);
  });

  test("on macOS graphite restores the bundle icon", async ({ page }) => {
    await openAppearance(page, { platform: "macos", commands: MAC_COMMANDS });
    await expect
      .poll(
        async () =>
          (await tauriCalls(page)).filter((c) => c.cmd === "set_app_icon")
            .length,
      )
      .toBeGreaterThan(0);
    const calls = (await tauriCalls(page)).filter(
      (c) => c.cmd === "set_app_icon",
    );
    expect(calls).toEqual([{ cmd: "set_app_icon", args: { png: null } }]);
  });

  test("off macOS the Dock icon is not touched", async ({ page }) => {
    await openAppearance(page, { settings: { app_icon_color: "#1b3326" } });
    await page.waitForTimeout(500);
    const calls = await tauriCalls(page);
    expect(calls.filter((c) => c.cmd === "set_app_icon")).toEqual([]);
  });
});
