import { test, expect, type Page } from "@playwright/test";
import { collectErrors, installTauriMock, tauriCalls } from "./tauriMock";

const UPDATE = {
  rid: 7,
  currentVersion: "2.0.0",
  version: "2.0.1",
  date: null,
  body: "",
  rawJson: {},
};

/**
 * Drives the download the way the updater plugin does: the page's channel
 * gets Started and Progress messages, then the test finishes or fails it.
 */
async function controlDownload(page: Page) {
  await page.addInitScript(() => {
    const w = window as unknown as Record<string, unknown>;
    const internals = w.__TAURI_INTERNALS__ as {
      invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
    };
    const mocked = internals.invoke;
    internals.invoke = (cmd, args) => {
      if (cmd !== "plugin:updater|download_and_install") {
        return mocked(cmd, args);
      }
      const channel = args?.onEvent as {
        onmessage: (m: unknown) => void;
      };
      channel.onmessage({ event: "Started", data: { contentLength: 1000 } });
      channel.onmessage({ event: "Progress", data: { chunkLength: 400 } });
      return new Promise((resolve, reject) => {
        w.__finishDownload = () => {
          channel.onmessage({ event: "Progress", data: { chunkLength: 600 } });
          channel.onmessage({ event: "Finished" });
          resolve(null);
        };
        w.__failDownload = () => reject("signature did not match");
      });
    };
  });
}

const footer = (page: Page) => page.locator(".settings-page").last();

test.describe("updates in the footer", () => {
  test("say nothing when update checks are off", async ({ page }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: false },
    });
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "General" })).toBeVisible();
    await expect(footer(page).getByText(/update/i)).toHaveCount(0);
    expect(
      (await tauriCalls(page)).some((c) => c.cmd === "plugin:updater|check"),
    ).toBe(false);
  });

  test("download with a progress bar, then restart into the new version", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await installTauriMock(page, {
      settings: { update_checks_enabled: true },
      commands: { "plugin:updater|check": UPDATE },
    });
    await controlDownload(page);
    await page.goto("/");

    const available = footer(page).getByRole("button", {
      name: "Update to 2.0.1",
    });
    await expect(available).toBeVisible();
    await available.click();

    await expect(footer(page).getByText(/Downloading…\s+40%/)).toBeVisible();
    await expect(footer(page).getByRole("progressbar")).toBeVisible();

    await page.evaluate(() =>
      (
        window as unknown as { __finishDownload: () => void }
      ).__finishDownload(),
    );
    await expect
      .poll(async () =>
        (await tauriCalls(page)).some(
          (c) => c.cmd === "plugin:process|restart",
        ),
      )
      .toBe(true);
    expect(errors).toEqual([]);
  });

  test("a failed check retries in minutes, not hours", async ({ page }) => {
    await page.clock.install();
    await installTauriMock(page, {
      settings: { update_checks_enabled: true },
      commands: { "plugin:updater|check": UPDATE },
    });
    // The first check gets a bad answer from the release server.
    await page.addInitScript(() => {
      const w = window as unknown as Record<string, unknown>;
      const internals = w.__TAURI_INTERNALS__ as {
        invoke: (
          cmd: string,
          args?: Record<string, unknown>,
        ) => Promise<unknown>;
      };
      const mocked = internals.invoke;
      let checks = 0;
      internals.invoke = (cmd, args) => {
        if (cmd === "plugin:updater|check" && ++checks === 1) {
          return Promise.reject(
            "update endpoint did not respond with a successful status code",
          );
        }
        return mocked(cmd, args);
      };
    });
    await page.goto("/");

    const available = footer(page).getByRole("button", {
      name: "Update to 2.0.1",
    });
    await expect(footer(page).getByText("Check for Updates")).toBeVisible();
    await page.clock.fastForward("01:59");
    await expect(available).toHaveCount(0);
    await page.clock.fastForward("00:02");
    await expect(available).toBeVisible();
  });

  test("a failed install says so and offers the update again", async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true },
      commands: { "plugin:updater|check": UPDATE },
    });
    await controlDownload(page);
    await page.goto("/");

    await footer(page).getByRole("button", { name: "Update to 2.0.1" }).click();
    await expect(footer(page).getByText(/Downloading…/)).toBeVisible();
    await page.evaluate(() =>
      (window as unknown as { __failDownload: () => void }).__failDownload(),
    );

    await expect(page.getByText("Update Failed").first()).toBeVisible();
    await expect(
      footer(page).getByRole("button", { name: "Update to 2.0.1" }),
    ).toBeVisible();
    expect(
      (await tauriCalls(page)).some((c) => c.cmd === "plugin:process|restart"),
    ).toBe(false);
  });
});
