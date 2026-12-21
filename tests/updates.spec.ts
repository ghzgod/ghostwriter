import { test, expect, type Page } from "./test";
import {
  collectErrors,
  emitTauriEvent,
  installTauriMock,
  tauriCalls,
  waitForListener,
} from "./tauriMock";
import { takeLayoutShifts, watchLayoutShifts } from "./layoutShift";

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
const sidebar = (page: Page) => page.locator("nav.sidebar");

/** The sidebar's offer leads to About, whose button installs. */
const installFromAbout = async (page: Page) => {
  await sidebar(page).getByRole("button", { name: "Update Available" }).click();
  await page
    .getByTestId("software-update")
    .getByRole("button", { name: "Update and Restart" })
    .click();
};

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

  test("say nothing while no update is installing", async ({ page }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true },
      commands: { "plugin:updater|check": UPDATE },
    });
    await page.goto("/");
    await expect(
      sidebar(page).getByRole("button", { name: "Update Available" }),
    ).toBeVisible();
    await expect(footer(page).getByText(/update/i)).toHaveCount(0);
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

    await installFromAbout(page);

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
      w.__checks = 0;
      internals.invoke = (cmd, args) => {
        if (
          cmd === "plugin:updater|check" &&
          (w.__checks = (w.__checks as number) + 1) === 1
        ) {
          return Promise.reject(
            "update endpoint did not respond with a successful status code",
          );
        }
        return mocked(cmd, args);
      };
    });
    await page.goto("/");

    const available = sidebar(page).getByRole("button", {
      name: "Update Available",
    });
    // The first, failed check has run.
    await page.waitForFunction(
      () => (window as unknown as { __checks: number }).__checks >= 1,
    );
    await expect(available).toHaveCount(0);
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

    await installFromAbout(page);
    await expect(footer(page).getByText(/Downloading…/)).toBeVisible();
    await page.evaluate(() =>
      (window as unknown as { __failDownload: () => void }).__failDownload(),
    );

    await expect(page.getByText("Update Failed").first()).toBeVisible();
    await expect(
      page
        .getByTestId("software-update")
        .getByRole("button", { name: "Update and Restart" }),
    ).toBeVisible();
    await expect(footer(page).getByText(/update/i)).toHaveCount(0);
    expect(
      (await tauriCalls(page)).some((c) => c.cmd === "plugin:process|restart"),
    ).toBe(false);
  });
});

/** Makes the update check wait, as a real one does, until `answerCheck`. */
const holdCheck = (page: Page) =>
  page.addInitScript(() => {
    const w = window as unknown as Record<string, unknown>;
    const internals = w.__TAURI_INTERNALS__ as {
      invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;
    };
    const mocked = internals.invoke;
    internals.invoke = (cmd, args) =>
      cmd === "plugin:updater|check"
        ? new Promise((done) => (w.__answerCheck = () => done(null)))
        : mocked(cmd, args);
  });

const answerCheck = (page: Page) =>
  page.evaluate(() =>
    (window as unknown as { __answerCheck: () => void }).__answerCheck(),
  );

const openAbout = async (page: Page) => {
  await page.goto("/");
  await page.getByRole("button", { name: "About" }).first().click();
  return page.getByTestId("software-update");
};

test.describe("updates on the About page", () => {
  test("the button says Checking, then No Updates, then goes back, and nothing moves", async ({
    page,
  }) => {
    // Automatic checks off, so only the click asks.
    await installTauriMock(page, {
      settings: { update_checks_enabled: true, update_checks_automatic: false },
    });
    await watchLayoutShifts(page);
    await holdCheck(page);
    await page.addInitScript(() =>
      localStorage.setItem(
        "ghostwriter.lastUpdateCheck",
        String(Date.now() - 3 * 60 * 60_000),
      ),
    );
    const row = await openAbout(page);
    await expect(row.getByText("Last checked 3 hours ago")).toBeVisible();
    const button = row.locator("[data-check-updates]");
    // Only the current label shows; the others hold the width.
    const shown = (label: string) =>
      Promise.all([
        expect(button).toHaveAccessibleName(label),
        expect
          .poll(() =>
            button.evaluate((b) =>
              Array.from(b.querySelectorAll("span:not(:has(span))"))
                .filter((s) => getComputedStyle(s).visibility === "visible")
                .map((s) => s.textContent),
            ),
          )
          .toEqual([label]),
      ]);
    const box = async () => {
      const b = (await button.boundingBox())!;
      return [b.x, b.y, b.width, b.height].map(Math.round);
    };
    const rowBox = async () => {
      const b = (await row.boundingBox())!;
      return [b.y, b.height].map(Math.round);
    };
    const [startButton, startRow] = [await box(), await rowBox()];
    await takeLayoutShifts(page);

    await button.click();
    await shown("Checking…");
    await expect(button).toBeDisabled();
    await expect(row.getByText("Last checked 3 hours ago")).toBeVisible();
    expect(await box()).toEqual(startButton);
    expect(await rowBox()).toEqual(startRow);

    await answerCheck(page);
    await shown("No Updates");
    await expect(button).toBeDisabled();
    await expect(row.getByText("Last checked this minute")).toBeVisible();
    expect(await box()).toEqual(startButton);
    expect(await rowBox()).toEqual(startRow);

    await expect(button).toHaveAccessibleName("Check for Updates", {
      timeout: 5000,
    });
    await shown("Check for Updates");
    await expect(button).toBeEnabled();
    expect(await box()).toEqual(startButton);
    expect(await rowBox()).toEqual(startRow);
    expect(await takeLayoutShifts(page)).toEqual([]);
  });

  test("Check for Updates is sized and centered like every other button", async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true, update_checks_automatic: false },
    });
    const row = await openAbout(page);
    const button = row.locator("[data-check-updates]");
    await expect(button).toBeVisible();
    const m = await button.evaluate((b) => {
      const r = b.getBoundingClientRect();
      const labels = Array.from(b.querySelectorAll("span:not(:has(span))"));
      const shown = labels
        .find((s) => getComputedStyle(s).visibility === "visible")!
        .getBoundingClientRect();
      return {
        width: r.width,
        widest: Math.max(...labels.map((s) => s.getBoundingClientRect().width)),
        offCenter: Math.abs(
          shown.left + shown.width / 2 - (r.left + r.width / 2),
        ),
      };
    });
    // A push button hugs its widest label: 12px padding and a 1px border
    // each side.
    expect(m.width, JSON.stringify(m)).toBeLessThanOrEqual(m.widest + 27);
    expect(m.offCenter, JSON.stringify(m)).toBeLessThanOrEqual(1);
  });

  test("a first check keeps the row's height", async ({ page }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true, update_checks_automatic: false },
    });
    await watchLayoutShifts(page);
    await holdCheck(page);
    const row = await openAbout(page);
    const height = async () => Math.round((await row.boundingBox())!.height);
    const before = await height();
    await takeLayoutShifts(page);
    await row.getByRole("button", { name: "Check for Updates" }).click();
    await expect(row.locator("button[data-check-updates]")).toBeDisabled();
    expect(await height()).toBe(before);
    await answerCheck(page);
    await expect(row.getByText("Last checked this minute")).toBeVisible();
    expect(await height()).toBe(before);
    expect(await takeLayoutShifts(page)).toEqual([]);
  });

  test("the last check's time is kept across launches", async ({ page }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true, update_checks_automatic: false },
    });
    await page.addInitScript(() =>
      localStorage.setItem(
        "ghostwriter.lastUpdateCheck",
        String(Date.now() - 3 * 60 * 60_000),
      ),
    );
    const row = await openAbout(page);
    await expect(row.getByText("Last checked 3 hours ago")).toBeVisible();
  });

  test("the app menu's Check for Updates answers on About", async ({
    page,
  }) => {
    await installTauriMock(page, { settings: { update_checks_enabled: true } });
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "General" })).toBeVisible();
    await waitForListener(page, "check-for-updates");
    // What the menu's click handler sends.
    await emitTauriEvent(page, "navigate-section", "about");
    await emitTauriEvent(page, "check-for-updates");
    const row = page.getByTestId("software-update");
    await expect(row.getByRole("button", { name: "No Updates" })).toBeVisible();
  });

  test("an available update installs from the row", async ({ page }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true },
      commands: { "plugin:updater|check": UPDATE },
    });
    await controlDownload(page);
    const row = await openAbout(page);
    await expect(row.getByText("Version 2.0.1 is available")).toBeVisible();
    await row.getByRole("button", { name: "Update and Restart" }).click();
    await expect(footer(page).getByText(/Downloading…/)).toBeVisible();
  });

  test("a failed check says the server could not be reached", async ({
    page,
  }) => {
    await installTauriMock(page, { settings: { update_checks_enabled: true } });
    await page.addInitScript(() => {
      const w = window as unknown as Record<string, unknown>;
      const internals = w.__TAURI_INTERNALS__ as {
        invoke: (
          cmd: string,
          args?: Record<string, unknown>,
        ) => Promise<unknown>;
      };
      const mocked = internals.invoke;
      internals.invoke = (cmd, args) =>
        cmd === "plugin:updater|check"
          ? Promise.reject("update endpoint did not respond")
          : mocked(cmd, args);
    });
    const row = await openAbout(page);
    await row.getByRole("button", { name: "Check for Updates" }).click();
    await expect(
      row.getByText("Couldn't reach the update server"),
    ).toBeVisible();
  });

  test("a click checks even when automatic checks are off", async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: false },
    });
    const row = await openAbout(page);
    await expect(row.getByText("Automatic checks are off")).toBeVisible();
    const checked = async () =>
      (await tauriCalls(page)).some((c) => c.cmd === "plugin:updater|check");
    expect(await checked()).toBe(false);
    await row.getByRole("button", { name: "Check for Updates" }).click();
    await expect.poll(checked).toBe(true);
    await expect(row.getByRole("button", { name: "No Updates" })).toBeVisible();
  });
});

const trayUpdateCalls = async (page: Page) =>
  (await tauriCalls(page))
    .filter((c) => c.cmd === "set_tray_update")
    .map((c) => c.args as { version: string | null; downloading: boolean });

test.describe("update alerts in the sidebar and the menu bar", () => {
  test("the sidebar row opens About, which offers the version", async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true },
      commands: { "plugin:updater|check": UPDATE },
    });
    await page.goto("/");

    const row = sidebar(page).getByRole("button", { name: "Update Available" });
    await expect(row).toBeVisible();
    await expect(row.getByText("1", { exact: true })).toBeVisible();
    await row.click();
    await expect(page.getByText("Version 2.0.1 is available")).toBeVisible();
    // It is a shortcut, never the selected section.
    await expect(row).not.toHaveAttribute("aria-current", "page");
  });

  test("the tray is told about the offer", async ({ page }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true },
      commands: { "plugin:updater|check": UPDATE },
    });
    await page.goto("/");
    await expect(
      sidebar(page).getByRole("button", { name: "Update Available" }),
    ).toBeVisible();
    await expect
      .poll(async () => (await trayUpdateCalls(page)).at(-1))
      .toEqual({ version: "2.0.1", downloading: false });
  });

  test("the menu bar item starts the download", async ({ page }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true },
      commands: { "plugin:updater|check": UPDATE },
    });
    await controlDownload(page);
    await page.goto("/");
    await expect(
      sidebar(page).getByRole("button", { name: "Update Available" }),
    ).toBeVisible();
    await waitForListener(page, "install-update");

    await emitTauriEvent(page, "install-update");

    await expect(footer(page).getByText(/Downloading…\s+40%/)).toBeVisible();
    const updating = sidebar(page).getByRole("button", { name: "Updating…" });
    await expect(updating).toBeVisible();
    await expect(updating.getByText("1", { exact: true })).toHaveCount(0);
    await expect
      .poll(async () => (await trayUpdateCalls(page)).at(-1))
      .toEqual({ version: "2.0.1", downloading: true });
  });

  test("nothing shows when there is no update", async ({ page }) => {
    await installTauriMock(page, {
      settings: { update_checks_enabled: true },
      commands: { "plugin:updater|check": null },
    });
    await page.goto("/");
    await expect(page.getByRole("heading", { name: "General" })).toBeVisible();
    await expect(
      sidebar(page).getByRole("button", { name: /Update/ }),
    ).toHaveCount(0);
    await expect
      .poll(async () => (await trayUpdateCalls(page)).length)
      .toBeGreaterThan(0);
    expect((await trayUpdateCalls(page)).every((c) => c.version === null)).toBe(
      true,
    );
  });
});
