import { test, expect, type Page } from "@playwright/test";
import {
  collectErrors,
  emitTauriEvent,
  installTauriMock,
  tauriCalls,
  waitForListener,
  type TauriMockOptions,
} from "./tauriMock";

async function openRecording(page: Page, options: TauriMockOptions = {}) {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, options);
  await page.goto("/");
  await page.getByRole("button", { name: "Recording" }).first().click();
  await expect(
    page.getByText("Cancel if nothing is heard", { exact: true }),
  ).toBeVisible();
}

const callsTo = async (page: Page, cmd: string) =>
  (await tauriCalls(page)).filter((c) => c.cmd === cmd);

test.describe("silence settings", () => {
  test("Cancel if nothing is heard saves the switch", async ({ page }) => {
    const errors = collectErrors(page);
    await openRecording(page);
    const toggle = page.getByRole("checkbox", {
      name: "Cancel if nothing is heard",
    });
    await expect(toggle).toBeChecked();
    await toggle.click({ force: true });
    await expect
      .poll(() => callsTo(page, "change_cancel_when_nothing_heard_setting"))
      .toEqual([
        {
          cmd: "change_cancel_when_nothing_heard_setting",
          args: { enabled: false },
        },
      ]);
    expect(errors).toEqual([]);
  });

  test("Stop when silent saves the switch and hides the timeout", async ({
    page,
  }) => {
    await openRecording(page);
    const toggle = page.getByRole("checkbox", { name: "Stop when silent" });
    await expect(toggle).toBeChecked();
    await expect(
      page.getByRole("slider", { name: "Silence Timeout" }),
    ).toBeVisible();

    await toggle.click({ force: true });
    await expect
      .poll(() => callsTo(page, "change_silence_timeout_enabled_setting"))
      .toEqual([
        {
          cmd: "change_silence_timeout_enabled_setting",
          args: { enabled: false },
        },
      ]);
    await expect(
      page.getByRole("slider", { name: "Silence Timeout" }),
    ).toHaveCount(0);
  });

  test("the timeout is hidden while Stop when silent starts off", async ({
    page,
  }) => {
    await openRecording(page, { settings: { silence_timeout_enabled: false } });
    await expect(
      page.getByRole("checkbox", { name: "Stop when silent" }),
    ).not.toBeChecked();
    await expect(page.getByText("Silence Timeout")).toHaveCount(0);
  });

  test("the timeout slider reads in seconds and minutes and saves", async ({
    page,
  }) => {
    await openRecording(page);
    const slider = page.getByRole("slider", { name: "Silence Timeout" });
    await expect(slider).toHaveAttribute("min", "10");
    await expect(slider).toHaveAttribute("max", "300");
    await expect(slider).toHaveAttribute("step", "5");
    await expect(slider).toHaveValue("60");
    await expect(slider).toHaveAttribute("aria-valuetext", "1 min");

    await slider.fill("90");
    await expect(slider).toHaveAttribute("aria-valuetext", "1 min 30 s");
    await slider.fill("45");
    await expect(slider).toHaveAttribute("aria-valuetext", "45 s");
    await expect
      .poll(async () =>
        (await callsTo(page, "change_silence_timeout_secs_setting")).map(
          (c) => c.args,
        ),
      )
      .toContainEqual({ secs: 45 });
  });
});

test.describe("the Cancelling overlay", () => {
  test("shows the compact working pill with its label", async ({ page }) => {
    await installTauriMock(page);
    await page.goto("/src/overlay/index.html");
    await waitForListener(page, "show-overlay");
    await emitTauriEvent(page, "show-overlay", "recording");
    await emitTauriEvent(page, "show-overlay", "cancelling");
    await expect(page.locator(".scard")).toHaveClass(/cworking/);
    await expect(page.locator(".wlabel")).toHaveText("Cancelling…");
  });

  test("replaces the Live panel with the compact pill", async ({ page }) => {
    await installTauriMock(page);
    await page.goto("/src/overlay/index.html");
    await waitForListener(page, "show-overlay");
    await emitTauriEvent(page, "show-overlay", "streaming");
    await expect(page.locator(".scard")).not.toHaveClass(/compact/);
    await emitTauriEvent(page, "show-overlay", "cancelling");
    await expect(page.locator(".scard")).toHaveClass(/compact/);
    await expect(page.locator(".wlabel")).toHaveText("Cancelling…");
  });
});
