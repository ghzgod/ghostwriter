import { test, expect } from "./test";
import { collectErrors, installTauriMock, tauriCalls } from "./tauriMock";

test.describe("history retention", () => {
  test("History shows both dropdowns and Keep recordings saves its own setting", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await installTauriMock(page, {
      settings: { history_retention: "month_1", recording_retention: "last_5" },
      commands: {
        update_recording_retention: null,
        preview_retention: { entries: 0, recordings: 0, selection: null },
      },
    });
    await page.goto("/");
    await page.locator('p[title="History"]').click();

    await expect(
      page.getByText("Keep Dictations", { exact: true }),
    ).toBeVisible();
    await expect(
      page.getByText("Keep Recordings", { exact: true }),
    ).toBeVisible();

    // Rows read: Keep Dictations (1 Month), Keep Recordings (Last 5).
    const recordings = page.getByRole("button", { name: "Last 5" });
    await expect(recordings).toBeVisible();
    await recordings.click();
    await page.getByRole("option", { name: "Off (audio never saved)" }).click();

    await expect
      .poll(async () =>
        (await tauriCalls(page)).filter(
          (c) => c.cmd === "update_recording_retention",
        ),
      )
      .toEqual([
        {
          cmd: "update_recording_retention",
          args: { retention: "off", selection: null },
        },
      ]);
    expect(
      (await tauriCalls(page)).some(
        (c) => c.cmd === "update_history_retention",
      ),
    ).toBe(false);
    expect(errors).toEqual([]);
  });

  test("a choice that would erase recordings asks first", async ({ page }) => {
    const errors = collectErrors(page);
    await installTauriMock(page, {
      settings: { history_retention: "month_1", recording_retention: "last_5" },
      commands: {
        update_recording_retention: null,
        preview_retention: { entries: 0, recordings: 2, selection: "original" },
      },
    });
    await page.goto("/");
    await page.locator('p[title="History"]').click();
    const saved = async () =>
      (await tauriCalls(page)).filter(
        (c) => c.cmd === "update_recording_retention",
      ).length;
    const chooseOff = async () => {
      await page.getByRole("button", { name: "Last 5" }).click();
      await page
        .getByRole("option", { name: "Off (audio never saved)" })
        .click();
    };

    await chooseOff();
    const dialog = page.getByRole("dialog", { name: "Delete 2 Recordings?" });
    await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(dialog).toBeHidden();
    expect(await saved()).toBe(0);
    await expect(page.getByRole("button", { name: "Last 5" })).toBeVisible();

    await chooseOff();
    await dialog.getByRole("button", { name: "Delete 2 Recordings" }).click();
    await expect.poll(saved).toBe(1);
    expect(errors).toEqual([]);
  });

  test("an equally large but different deletion needs fresh consent", async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: { history_retention: "month_1", recording_retention: "last_5" },
      commands: { update_recording_retention: null },
    });
    await page.goto("/");
    await page.evaluate(() => {
      const bridge = (
        window as unknown as {
          __TAURI_INTERNALS__: {
            invoke: (cmd: string, args: unknown) => Promise<unknown>;
          };
        }
      ).__TAURI_INTERNALS__;
      const invoke = bridge.invoke;
      let first = true;
      bridge.invoke = async (cmd, args) => {
        if (cmd !== "preview_retention") return invoke(cmd, args);
        const selection = first ? "initial" : "changed";
        first = false;
        return { entries: 0, recordings: 2, selection };
      };
    });
    await page.locator('p[title="History"]').click();
    await page.getByRole("button", { name: "Last 5" }).click();
    await page.getByRole("option", { name: "Off (audio never saved)" }).click();
    const dialog = page.getByRole("dialog");
    const confirm = dialog.getByRole("button", { name: "Delete 2 Recordings" });
    const updates = async () =>
      (await tauriCalls(page)).filter(
        (c) => c.cmd === "update_recording_retention",
      );
    await confirm.click();
    await expect(dialog.getByRole("status")).toContainText(
      "items to delete have changed",
    );
    await expect(dialog.getByRole("button", { name: "Cancel" })).toBeFocused();
    expect(await updates()).toHaveLength(0);
    await confirm.click();
    await expect.poll(updates).toEqual([
      {
        cmd: "update_recording_retention",
        args: { retention: "off", selection: "changed" },
      },
    ]);
  });

  test("deleting a dictation asks first", async ({ page }) => {
    const errors = collectErrors(page);
    const entry = {
      id: 1,
      file_name: "a.gwa",
      timestamp: 1_700_000_000,
      saved: true,
      title: "Dictation",
      transcription_text: "a paper boat",
      post_processed_text: null,
      post_process_prompt: null,
      post_process_requested: false,
    };
    await installTauriMock(page, {
      commands: {
        get_history_entries: { entries: [entry], has_more: false },
        delete_history_entry: null,
      },
    });
    await page.goto("/");
    await page.locator('p[title="History"]').click();
    const deleted = async () =>
      (await tauriCalls(page)).filter((c) => c.cmd === "delete_history_entry")
        .length;

    await page.getByTitle("Delete Entry").click();
    const dialog = page.getByRole("dialog", { name: "Delete This Dictation?" });
    await expect(dialog).toContainText("It is starred.");
    await page.keyboard.press("Escape");
    await expect(dialog).toBeHidden();
    expect(await deleted()).toBe(0);

    await page.getByTitle("Delete Entry").click();
    await dialog.getByRole("button", { name: "Delete", exact: true }).click();
    await expect.poll(deleted).toBe(1);
    await expect(page.getByText("a paper boat")).toBeHidden();
    expect(errors).toEqual([]);
  });

  test("an entry with no recording has Play and Transcribe again disabled", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    const entry = {
      id: 1,
      file_name: "",
      timestamp: 1700000000,
      saved: false,
      title: "t",
      transcription_text: "hello there",
      post_processed_text: null,
      post_process_prompt: null,
      post_process_requested: false,
      source_name: null,
      language: null,
      language_source: null,
      word_changes: [],
      duration_ms: null,
    };
    await installTauriMock(page, {
      commands: { get_history_entries: { entries: [entry], has_more: false } },
    });
    await page.goto("/");
    await page.locator('p[title="History"]').click();
    await expect(page.getByText("hello there")).toBeVisible();
    await expect(page.getByTitle("Play")).toBeDisabled();
    await expect(page.getByTitle("Transcribe Again")).toBeDisabled();
    expect(errors).toEqual([]);
  });
});
