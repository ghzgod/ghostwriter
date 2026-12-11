import { test, expect } from "@playwright/test";
import { collectErrors, installTauriMock } from "./tauriMock";

const row = (id: number, extra: Record<string, unknown>) => ({
  id,
  file_name: `ghostwriter-${id}.wav`,
  timestamp: 1700000000 + id,
  saved: false,
  title: `Row ${id}`,
  transcription_text: "",
  post_processed_text: null,
  post_process_prompt: null,
  post_process_requested: false,
  source_name: null,
  language: null,
  language_source: null,
  word_changes: [],
  duration_ms: null,
  ...extra,
});

test.describe("history rows with no text", () => {
  test("each outcome says why, and an old row keeps the failure line", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await installTauriMock(page, {
      commands: {
        get_history_entries: {
          entries: [
            row(5, { outcome: "no_audio" }),
            row(4, { outcome: "nothing_heard" }),
            row(3, { outcome: "failed" }),
            row(2, { outcome: null }),
            row(1, { outcome: "failed", file_name: "" }),
            row(6, { transcription_text: "typed words", outcome: null }),
          ],
          has_more: false,
        },
      },
    });
    await page.goto("/");
    await page.locator('p[title="History"]').click();

    await expect(page.getByText("typed words")).toBeVisible();
    await expect(
      page.getByText("No audio detected", { exact: true }),
    ).toHaveCount(1);
    await expect(
      page.getByText("Nothing recognizable was heard", { exact: true }),
    ).toHaveCount(1);
    // The failed row and the old row (no outcome) both keep today's line.
    await expect(
      page.getByText(
        "Transcription failed. Choose Transcribe again to retry.",
        { exact: true },
      ),
    ).toHaveCount(2);
    await expect(
      page.getByText("Transcription failed, and no recording was kept.", {
        exact: true,
      }),
    ).toHaveCount(1);
    expect(errors).toEqual([]);
  });
});
