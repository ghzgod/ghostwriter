import { test, expect } from "@playwright/test";
import { collectErrors, installTauriMock, tauriCalls } from "./tauriMock";

test.describe("history retention", () => {
  test("History shows both dropdowns and Keep recordings saves its own setting", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await installTauriMock(page, {
      settings: { history_retention: "month_1", recording_retention: "last_5" },
      commands: { update_recording_retention: null },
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
    await page.getByRole("button", { name: "Off (audio never saved)" }).click();

    await expect
      .poll(async () =>
        (await tauriCalls(page)).filter(
          (c) => c.cmd === "update_recording_retention",
        ),
      )
      .toEqual([
        { cmd: "update_recording_retention", args: { retention: "off" } },
      ]);
    expect(
      (await tauriCalls(page)).some(
        (c) => c.cmd === "update_history_retention",
      ),
    ).toBe(false);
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
