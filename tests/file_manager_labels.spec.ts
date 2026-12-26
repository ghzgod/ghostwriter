import { test, expect, type Page } from "./test";
import { installModelApp, READY_ID } from "./modelFixtures";
import { installTauriMock } from "./tauriMock";

const LABELS = {
  macos: "Show in Finder",
  windows: "Show in File Explorer",
  linux: "Show in Folder",
};

for (const [platform, label] of Object.entries(LABELS)) {
  test(`folders and files are named for ${platform}`, async ({ page }) => {
    await installModelApp(page);
    // Added after the fixture's own platform, so it wins.
    await page.addInitScript((os) => {
      const w = window as unknown as {
        __TAURI_OS_PLUGIN_INTERNALS__: Record<string, string>;
      };
      w.__TAURI_OS_PLUGIN_INTERNALS__.platform = os;
      w.__TAURI_OS_PLUGIN_INTERNALS__.os_type = os;
    }, platform);
    await page.goto("/");

    await page.locator('p[title="History"]').click();
    const folder = page.getByRole("button", { name: "Open Recordings Folder" });
    await expect(folder).toHaveText("Open Folder");

    await page.locator('p[title="Models"]').click();
    const row = page.locator(`[data-row="${READY_ID()}"]`);
    await row.getByRole("button", { name: /More actions/ }).focus();
    await page.keyboard.press("Enter");
    const menu = page.getByRole("menu");
    await expect(menu.getByRole("menuitem").first()).toBeFocused();
    await page.keyboard.press("ArrowDown");
    const reveal = menu.getByRole("menuitem", { name: / in / });
    await expect(reveal).toBeFocused();
    await expect(reveal).toHaveText(label);
    await page.keyboard.press("Escape");
    await expect(
      row.getByRole("button", { name: /More actions/ }),
    ).toBeFocused();
  });
}

/** Makes one command fail the way a backend error does. */
const failing = (page: Page, command: string) =>
  page.addInitScript((name) => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = (cmd, args) =>
      cmd === name ? Promise.reject("No such folder") : invoke(cmd, args);
  }, command);

test("a folder that fails to open raises a notice", async ({ page }) => {
  await installTauriMock(page);
  await failing(page, "open_recordings_folder");
  await page.goto("/");
  await page.locator('p[title="History"]').click();
  await page.getByRole("button", { name: "Open Recordings Folder" }).click();
  // The pop-up and the copy screen readers announce.
  await expect(
    page.getByText("Folder Could Not Be Opened").first(),
  ).toBeVisible();
});
