import { test, expect } from "@playwright/test";
import { installTauriMock, tauriCalls } from "./tauriMock";

const KEY = "ghostwriter.reopenAfterUpdate";

test("after an update, the settings window reopens on the page it was on", async ({
  page,
}) => {
  await installTauriMock(page);
  // What the update left behind just before it relaunched the app.
  await page.addInitScript(
    ([key]) => localStorage.setItem(key, "dictionary"),
    [KEY],
  );
  await page.goto("/");
  await expect(
    page.getByRole("heading", { name: "Dictionary", exact: true }),
  ).toBeVisible();
  const shown = (await tauriCalls(page)).filter(
    (c) => c.cmd === "show_main_window_command",
  );
  expect(shown.length).toBeGreaterThan(0);
  // Read once: a later launch starts normally.
  expect(await page.evaluate((key) => localStorage.getItem(key), KEY)).toBe(
    null,
  );
});

test("a normal launch opens no window and starts on General", async ({
  page,
}) => {
  await installTauriMock(page);
  await page.goto("/");
  await expect(
    page.getByRole("heading", { name: "General", exact: true }),
  ).toBeVisible();
  const shown = (await tauriCalls(page)).filter(
    (c) => c.cmd === "show_main_window_command",
  );
  expect(shown).toEqual([]);
});
