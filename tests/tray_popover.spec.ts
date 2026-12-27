import { test, expect, type Page } from "./test";
import {
  collectErrors,
  emitTauriEvent,
  installTauriMock,
  setTauriCommand,
  tauriCalls,
  waitForListener,
  type TauriMockOptions,
} from "./tauriMock";

const POPOVER_URL = "/src/popover/index.html";
const MODEL_NAME =
  "Parakeet Test Model With A Very Long Name That Must Truncate";

async function openPopover(page: Page, options: TauriMockOptions = {}) {
  await installTauriMock(page, {
    platform: "macos",
    ...options,
    settings: {
      selected_model: "test-model",
      spoken_languages: ["en", "de"],
      autostart_enabled: false,
      ...options.settings,
    },
    commands: {
      get_available_models: [
        {
          id: "test-model",
          name: MODEL_NAME,
          description: "",
          filename: "",
          is_downloaded: true,
          is_custom: false,
          supported_languages: ["en", "de"],
        },
      ],
      get_current_model: "test-model",
      ...options.commands,
    },
  });
  await page.goto(POPOVER_URL);
  for (const name of ["tray-status", "show-overlay", "tray-popover-shown"]) {
    await waitForListener(page, name);
  }
  await expect(page.locator(".tp")).toBeVisible();
}

const rows = (page: Page) => page.locator(".tp-row:is(button), .tp-row input");

test.describe("menu bar popover", () => {
  test("a reused popover follows a changed interface language", async ({
    page,
  }) => {
    await openPopover(page);
    await expect(page.getByText("Quit Ghostwriter")).toBeVisible();
    await setTauriCommand(page, "get_app_settings", {
      app_language: "de",
      selected_model: "test-model",
      spoken_languages: ["en", "de"],
      bindings: {},
    });
    await emitTauriEvent(page, "tray-popover-shown", "idle");
    await expect(page.getByText("Ghostwriter beenden")).toBeVisible();
  });

  test("renders the summary rows and the menu rows from live data", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await openPopover(page);

    await expect(page.locator(".tp-name")).toHaveText("Ghostwriter");
    await expect(page.locator(".tp-ready")).toHaveAttribute(
      "data-tone",
      "ready",
    );
    await expect(page.locator(".tp-value").first()).toContainText("English");
    const model = page.locator(".tp-value").nth(1);
    await expect(model).toHaveText(MODEL_NAME);
    // Too long for the row: clipped with an ellipsis, full name in the tooltip.
    const clipped = await model.evaluate(
      (el) =>
        getComputedStyle(el).textOverflow === "ellipsis" &&
        el.scrollWidth > el.clientWidth,
    );
    expect(clipped).toBe(true);
    await expect(model).toHaveAttribute("title", MODEL_NAME);
    await expect(page.locator(".tp-keybox")).toBeVisible();
    await expect(page.getByRole("checkbox")).not.toBeChecked();
    await expect(page.locator(".tp-menu")).toHaveCount(3);
    expect(errors).toEqual([]);
  });

  test("the header follows the backend state", async ({ page }) => {
    await openPopover(page);
    const status = page.locator(".tp-ready");
    await emitTauriEvent(page, "tray-status", "recording");
    await expect(status).toHaveAttribute("data-tone", "busy");
    await emitTauriEvent(page, "tray-status", "transcribing");
    await expect(status).toContainText("Transcribing");
    await emitTauriEvent(page, "show-overlay", "processing");
    await expect(status).toContainText("Proofreading");
    await emitTauriEvent(page, "tray-status", "idle");
    await expect(status).toHaveAttribute("data-tone", "ready");
  });

  test("the login switch sets autostart and start hidden in one command", async ({
    page,
  }) => {
    await openPopover(page);
    const toggle = page.getByRole("checkbox");
    await page.locator(".is-switch .tp-label").click();
    await expect(toggle).toBeChecked();
    const calls = await tauriCalls(page);
    expect(calls).toContainEqual({
      cmd: "change_autostart_setting",
      args: { enabled: true },
    });
    // The one command saves both, so half of it can't be left behind.
    expect(calls.map((c) => c.cmd)).not.toContain(
      "change_start_hidden_setting",
    );
  });

  test("rows open the main window on their page", async ({ page }) => {
    await openPopover(page);
    await rows(page).nth(0).click();
    await rows(page).nth(1).click();
    await page.locator(".tp-menu").nth(1).click();
    const opened = (await tauriCalls(page))
      .filter((c) => c.cmd === "popover_open_main")
      .map((c) => (c.args as { section: string | null }).section);
    expect(opened).toEqual(["general", "models", null]);
  });

  test("arrow keys move focus between rows and draw a ring", async ({
    page,
  }) => {
    await openPopover(page);
    const all = rows(page);
    const count = await all.count();
    expect(count).toBe(7);

    await page.keyboard.press("ArrowDown");
    await expect(all.nth(0)).toBeFocused();
    const ring = await all
      .nth(0)
      .evaluate((el) => getComputedStyle(el).outlineStyle);
    expect(ring).toBe("solid");
    const width = await all
      .nth(0)
      .evaluate((el) => getComputedStyle(el).outlineWidth);
    expect(width).toBe("2px");

    await page.keyboard.press("ArrowDown");
    await expect(all.nth(1)).toBeFocused();
    await page.keyboard.press("ArrowUp");
    await expect(all.nth(0)).toBeFocused();
    await page.keyboard.press("End");
    await expect(all.nth(count - 1)).toBeFocused();
    await page.keyboard.press("ArrowDown");
    await expect(all.nth(0)).toBeFocused();
  });

  test("Return activates a row and Escape asks to hide", async ({ page }) => {
    await openPopover(page);
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    expect(
      (await tauriCalls(page)).some((c) => c.cmd === "popover_open_main"),
    ).toBe(true);
    await page.keyboard.press("Escape");
    expect(
      (await tauriCalls(page)).some((c) => c.cmd === "hide_tray_popover"),
    ).toBe(true);
  });

  test("Return and Space toggle the login switch from the keyboard", async ({
    page,
  }) => {
    await openPopover(page);
    const toggle = page.getByRole("checkbox");
    await toggle.focus();
    await page.keyboard.press("Enter");
    await expect(toggle).toBeChecked();
    await page.keyboard.press("Space");
    await expect(toggle).not.toBeChecked();
  });
});

test("a refused Open at Login change shows in the status line", async ({
  page,
}) => {
  await openPopover(page);
  await page.evaluate(() => {
    const internals = (window as unknown as Record<string, unknown>)
      .__TAURI_INTERNALS__ as {
      invoke: (cmd: string, args?: unknown) => Promise<unknown>;
    };
    const mocked = internals.invoke;
    internals.invoke = (cmd, args) =>
      cmd === "change_autostart_setting"
        ? Promise.reject("refused")
        : mocked(cmd, args);
  });
  await page.locator(".is-switch .tp-label").click();
  const status = page.locator(".tp-ready");
  await expect(status).toHaveAttribute("data-tone", "error");
  await expect(status).not.toContainText("Ready");
  // A longer message wraps, whole, inside the panel.
  const text = page.locator(".tp-status-text");
  await text.evaluate((el) => (el.textContent = "Налаштування не збережено"));
  const [cut, inside] = await text.evaluate((el) => {
    const box = el.getBoundingClientRect();
    const panel = el.closest(".tp")!.getBoundingClientRect();
    return [
      el.scrollWidth > el.clientWidth || el.scrollHeight > el.clientHeight + 1,
      box.right <= panel.right && box.left >= panel.left,
    ];
  });
  expect(cut).toBe(false);
  expect(inside).toBe(true);
  await expect(page.getByRole("checkbox")).not.toBeChecked();
  // The next opening starts clean.
  await emitTauriEvent(page, "tray-popover-shown", "idle");
  await expect(status).toHaveAttribute("data-tone", "ready");
});
