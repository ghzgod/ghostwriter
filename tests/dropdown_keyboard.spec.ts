import { test, expect, type Page } from "./test";
import { installTauriMock, tauriCalls } from "./tauriMock";

const openFixture = async (page: Page, query = "") => {
  await installTauriMock(page);
  await page.setViewportSize({ width: 880, height: 680 });
  await page.goto(`/tests/fixtures/dropdown.html${query}`);
};

const trigger = (page: Page, name: string) =>
  page.getByRole("button", { name, exact: true });
const option = (page: Page, name: string) =>
  page.getByRole("option", { name, exact: true });
const commits = (page: Page) => page.getByTestId("commits");

test.describe("listbox by keyboard", () => {
  test("repeated values are told apart by their setting", async ({ page }) => {
    await openFixture(page);
    await expect(trigger(page, "Keep Notes, Last 5")).toHaveAttribute(
      "aria-haspopup",
      "listbox",
    );
    await expect(trigger(page, "Keep Clips, Last 5")).toBeVisible();
  });

  for (const key of ["Enter", "Space", "ArrowDown", "ArrowUp"]) {
    test(`${key} opens on a choice`, async ({ page }) => {
      await openFixture(page);
      const button = trigger(page, "Fruit, Cherry");
      await button.focus();
      await page.keyboard.press(key);
      await expect(button).toHaveAttribute("aria-expanded", "true");
      const id = await button.getAttribute("aria-controls");
      await expect(page.locator(`[id="${id}"]`)).toHaveRole("listbox");
      // ArrowUp opens at the last enabled option, the rest at the chosen one.
      await expect(
        option(page, key === "ArrowUp" ? "Item 40" : "Cherry"),
      ).toBeFocused();
    });
  }

  test("moving skips disabled options and commits nothing", async ({
    page,
  }) => {
    await openFixture(page);
    await trigger(page, "Fruit, Cherry").focus();
    await page.keyboard.press("Enter");
    await expect(option(page, "Cherry")).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await page.keyboard.press("ArrowUp");
    await expect(option(page, "Blueberry")).toBeFocused();
    await page.keyboard.press("ArrowUp");
    await expect(option(page, "Apricot")).toBeFocused();
    await page.keyboard.press("End");
    await expect(option(page, "Item 40")).toBeFocused();
    await expect(option(page, "Item 40")).toBeInViewport({ ratio: 1 });
    await page.keyboard.press("Home");
    await expect(option(page, "Apricot")).toBeFocused();
    await expect(option(page, "Apricot")).toBeInViewport({ ratio: 1 });
    await expect(page.getByRole("listbox")).toBeVisible();
    await expect(option(page, "Apple")).toBeDisabled();
    await expect(commits(page)).toHaveText("0");
  });

  test("typed letters jump to a match", async ({ page }) => {
    await openFixture(page);
    await trigger(page, "Fruit, Cherry").focus();
    await page.keyboard.press("Enter");
    await page.keyboard.type("bl");
    await expect(option(page, "Blueberry")).toBeFocused();
    await page.waitForTimeout(600);
    await page.keyboard.type("item 3");
    await expect(option(page, "Item 3")).toBeFocused();
    await expect(commits(page)).toHaveText("0");
  });

  for (const key of ["Enter", "Space"]) {
    test(`${key} commits and returns to the button`, async ({ page }) => {
      await openFixture(page);
      await trigger(page, "Keep Notes, Last 5").focus();
      await page.keyboard.press("Enter");
      await page.keyboard.press("ArrowDown");
      await page.keyboard.press(key);
      await expect(page.getByRole("listbox")).toHaveCount(0);
      await expect(trigger(page, "Keep Notes, Forever")).toBeFocused();
      await expect(commits(page)).toHaveText("1");
    });
  }

  test("Escape closes without a change", async ({ page }) => {
    await openFixture(page);
    await trigger(page, "Keep Notes, Last 5").focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Escape");
    await expect(page.getByRole("listbox")).toHaveCount(0);
    await expect(trigger(page, "Keep Notes, Last 5")).toBeFocused();
    await expect(commits(page)).toHaveText("0");
  });

  test("Tab and Shift+Tab close and move on from the button", async ({
    page,
  }) => {
    await openFixture(page);
    const button = trigger(page, "Keep Clips, Last 5");
    for (const key of ["Tab", "Shift+Tab"]) {
      await button.focus();
      await page.keyboard.press(key);
      const next = await page.evaluate(
        () => document.activeElement?.getAttribute("aria-label") ?? "",
      );
      await button.focus();
      await page.keyboard.press("Enter");
      await page.keyboard.press(key);
      await expect(page.getByRole("listbox")).toHaveCount(0);
      expect(
        await page.evaluate(
          () => document.activeElement?.getAttribute("aria-label") ?? "",
        ),
      ).toBe(next);
    }
    await expect(commits(page)).toHaveText("0");
  });

  test("after a pointer opens it, the arrows move in", async ({ page }) => {
    await openFixture(page);
    await trigger(page, "Fruit, Cherry").click();
    await page.keyboard.press("ArrowDown");
    await expect(option(page, "Cherry")).toBeFocused();
  });
});

test.describe("listbox in a dialog", () => {
  const openInDialog = async (page: Page) => {
    await openFixture(page);
    await page.getByRole("button", { name: "Open Dialog" }).focus();
    await page.keyboard.press("Enter");
    const dialog = page.getByRole("dialog");
    await expect(dialog).toBeFocused();
    await dialog.getByRole("button", { name: "Keep Drafts, Last 5" }).focus();
    await page.keyboard.press("Enter");
    return dialog;
  };

  test("the list is part of the dialog and Escape takes one layer", async ({
    page,
  }) => {
    const dialog = await openInDialog(page);
    await expect(dialog.getByRole("listbox")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("listbox")).toHaveCount(0);
    await expect(dialog).toBeVisible();
    await expect(
      dialog.getByRole("button", { name: "Keep Drafts, Last 5" }),
    ).toBeFocused();
    await page.keyboard.press("Escape");
    await expect(dialog).toHaveCount(0);
  });

  test("Tab stays in the dialog's loop", async ({ page }) => {
    const dialog = await openInDialog(page);
    // The dropdown is the dialog's last stop, so Tab wraps to Close.
    await page.keyboard.press("Tab");
    await expect(page.getByRole("listbox")).toHaveCount(0);
    await expect(dialog.getByRole("button", { name: "Close" })).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    await expect(
      dialog.getByRole("button", { name: "Keep Drafts, Last 5" }),
    ).toBeFocused();
  });

  test("Escape takes the list first after a pointer opens it", async ({
    page,
  }) => {
    await openFixture(page);
    await page.getByRole("button", { name: "Open Dialog" }).click();
    await page.getByRole("button", { name: "Keep Drafts, Last 5" }).click();
    await page.keyboard.press("Escape");
    await expect(page.getByRole("listbox")).toHaveCount(0);
    await expect(page.getByRole("dialog")).toBeVisible();
  });
});

test.describe("listbox right to left", () => {
  test("opens over its button and works by keyboard", async ({ page }) => {
    await openFixture(page, "?dir=rtl");
    const button = trigger(page, "Keep Notes, Last 5");
    await button.focus();
    await page.keyboard.press("Enter");
    const b = (await button.boundingBox())!;
    const l = (await page.getByRole("listbox").boundingBox())!;
    expect(Math.abs(l.x + l.width - (b.x + b.width + 4))).toBeLessThanOrEqual(
      1,
    );
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(trigger(page, "Keep Notes, Forever")).toBeFocused();
  });
});

test.describe("in the app", () => {
  test("History names both retention settings and keeps focus after saving", async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: { history_retention: "last_5", recording_retention: "last_5" },
      commands: {
        preview_retention: { entries: 0, recordings: 0, selection: null },
      },
      latencyMs: 50,
    });
    await page.goto("/");
    await page.locator('p[title="History"]').click();
    await expect(trigger(page, "Keep Dictations, Last 5")).toBeVisible();
    const recordings = trigger(page, "Keep Recordings, Last 5");
    await recordings.focus();
    await page.keyboard.press("Enter");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(
      page.getByRole("button", { name: /^Keep Recordings, / }),
    ).toBeFocused();
    await expect
      .poll(
        async () =>
          (await tauriCalls(page)).filter(
            (c) => c.cmd === "update_recording_retention",
          ).length,
      )
      .toBe(1);
  });
});
