import type { Page } from "@playwright/test";
import { test, expect } from "./test";
import { collectErrors, emitTauriEvent, installTauriMock } from "./tauriMock";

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

test("a new search drops the Show Original choice", async ({ page }) => {
  await installTauriMock(page, {
    commands: {
      get_history_entries: {
        entries: [
          row(1, {
            transcription_text: "vel zorp",
            post_processed_text: "Vel quill.",
          }),
        ],
        has_more: false,
      },
    },
  });
  await page.goto("/");
  await page.locator('p[title="History"]').click();
  await page.getByRole("button", { name: "Show Original" }).click();
  await expect(page.getByText("vel zorp")).toBeVisible();
  await page.getByRole("searchbox").fill("quill");
  await expect(page.getByText("Vel quill.")).toBeVisible();
});

test("a recording that stays behind is named as such", async ({ page }) => {
  await installTauriMock(page, {
    commands: {
      get_history_entries: {
        entries: [row(1, { transcription_text: "vel zorp" })],
        has_more: false,
      },
      delete_history_entry: false,
    },
  });
  await page.goto("/");
  await page.locator('p[title="History"]').click();
  await page.getByRole("button", { name: "Delete Entry" }).click();
  await page
    .getByRole("dialog")
    .getByRole("button", { name: "Delete", exact: true })
    .click();
  await expect(page.getByText("Recording Not Removed").first()).toBeVisible();
  await expect(page.getByText(/Setting saved/)).toHaveCount(0);
});

test("a file proofread by an earlier version shows and copies its original text", async ({
  page,
}) => {
  await installTauriMock(page, {
    commands: {
      get_file_transcriptions: {
        entries: [
          row(1, {
            source_name: "quillon.mp3",
            transcription_text: "vel zorp",
            post_processed_text: "Vel quill.",
          }),
        ],
        has_more: false,
      },
      retry_history_entry_transcription: false,
    },
  });
  await page.addInitScript(() => {
    const w = window as unknown as { __copied: string[] };
    w.__copied = [];
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async (text: string) => void w.__copied.push(text) },
    });
  });
  await page.goto("/");
  await page.locator('p[title="Transcribe Files"]').click();
  await expect(page.getByText("Vel quill.")).toBeVisible();
  const copied = () =>
    page.evaluate(() => (window as unknown as { __copied: string[] }).__copied);
  const copy = page.getByRole("button", { name: /^Cop(y|ied)/ });
  await page.getByRole("button", { name: "Show Original" }).click();
  await expect(page.getByText("vel zorp")).toBeVisible();
  await copy.click();
  await expect.poll(copied).toEqual(["vel zorp"]);
  await page.getByRole("button", { name: "Show Final Text" }).click();
  await expect(page.getByText("Vel quill.")).toBeVisible();
  await copy.click();
  await expect.poll(copied).toEqual(["vel zorp", "Vel quill."]);

  // An update about to restart the app starts nothing and says so.
  await page.getByRole("button", { name: "Transcribe again" }).click();
  await expect(
    page.getByText("An Update Is About to Restart the App").first(),
  ).toBeVisible();
});

test("a dictation whose words were all deleted says so and offers the original", async ({
  page,
}) => {
  await installTauriMock(page, {
    commands: {
      get_history_entries: {
        entries: [
          row(1, {
            transcription_text: "vel zorp ".repeat(200).trim(),
            post_processed_text: "",
          }),
        ],
        has_more: false,
      },
    },
  });
  await page.goto("/");
  await page.locator('p[title="History"]').click();
  await expect(
    page.getByText("All text was deleted before it was typed"),
  ).toBeVisible();
  const copy = page.getByRole("button", { name: /^Copy/ });
  await expect(copy).toBeDisabled();
  await page.getByRole("button", { name: "Show Original" }).click();
  await expect(page.getByText("vel zorp")).toBeVisible();
  await expect(copy).toBeEnabled();
  // The empty text has nothing to unfold.
  const more = page.getByRole("button", { name: /^Show (More|Less)$/ });
  await expect(more).toHaveCount(1);
  await more.click();
  await page.getByRole("button", { name: "Show Final Text" }).click();
  await expect(
    page.getByText("All text was deleted before it was typed"),
  ).toBeVisible();
  await expect(more).toHaveCount(0);
});

test("an imported file can be starred to keep its audio, and one without audio can't", async ({
  page,
}) => {
  await installTauriMock(page, {
    commands: {
      get_file_transcriptions: {
        entries: [
          row(2, { source_name: "quillon.mp3", transcription_text: "zorp" }),
          row(1, {
            source_name: "vantry.mp3",
            transcription_text: "brell",
            file_name: "",
          }),
        ],
        has_more: false,
      },
      set_history_entry_saved: null,
    },
  });
  await page.goto("/");
  await page.locator('p[title="Transcribe Files"]').click();
  const star = page.getByRole("button", {
    name: "Star to keep the audio when Keep Recordings is off",
  });
  const starred = page.getByRole("button", { name: /^Starred/ });
  await expect(
    page.getByRole("button", { name: "No audio copy to keep" }),
  ).toBeDisabled();
  await star.click();
  await expect(starred).toBeVisible();
  await expect(star).toHaveCount(0);
  await starred.click();
  await expect(star).toBeVisible();
});

test("a star that could not be saved is taken back", async ({ page }) => {
  await installTauriMock(page, {
    commands: {
      get_file_transcriptions: {
        entries: [
          row(1, { source_name: "quillon.mp3", transcription_text: "zorp" }),
        ],
        has_more: false,
      },
    },
  });
  await page.goto("/");
  await page.locator('p[title="Transcribe Files"]').click();
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __refuse: () => void;
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "set_history_entry_saved")
        await new Promise<void>((_, fail) => {
          w.__refuse = () => fail("disk full");
        });
      return invoke(cmd, args);
    };
  });
  const star = page.getByRole("button", { name: /^Star to keep/ });
  const starred = page.getByRole("button", { name: /^Starred/ });
  await star.click();
  await expect(starred).toBeVisible();
  await page.evaluate(() =>
    (window as unknown as { __refuse: () => void }).__refuse(),
  );
  await expect(star).toBeVisible();
  await expect(starred).toHaveCount(0);
});

/** Opens Transcribe Files on one recording. Each save of its star waits for
 * `answer`, and `asked` lists what the saves so far asked for. */
const openStarred = async (page: Page, saved: boolean) => {
  await installTauriMock(page, {
    commands: {
      get_file_transcriptions: {
        entries: [
          row(1, {
            source_name: "quillon.mp3",
            file_name: "quillon.gwa",
            transcription_text: "zorp",
            saved,
          }),
        ],
        has_more: false,
      },
    },
  });
  await page.goto("/");
  await page.locator('p[title="Transcribe Files"]').click();
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __asked: boolean[];
      __answers: { ok: () => void; refuse: () => void }[];
      __hold: boolean;
      __release?: () => void;
    };
    w.__hold = false;
    w.__asked = [];
    w.__answers = [];
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "get_file_transcriptions" && w.__hold) {
        const old = await invoke(cmd, args);
        await new Promise<void>((done) => (w.__release = done));
        return old;
      }
      if (cmd !== "set_history_entry_saved") return invoke(cmd, args);
      w.__asked.push((args as { saved: boolean }).saved);
      await new Promise<void>((ok, fail) => {
        w.__answers.push({ ok, refuse: () => fail("disk full") });
      });
      return null;
    };
  });
  const asked = () =>
    page.evaluate(() => (window as unknown as { __asked: boolean[] }).__asked);
  const answer = async (save: number, how: "ok" | "refuse") => {
    await expect.poll(async () => (await asked()).length).toBeGreaterThan(save);
    await page.evaluate(
      ([save, how]) =>
        (
          window as unknown as {
            __answers: Record<"ok" | "refuse", () => void>[];
          }
        ).__answers[save][how](),
      [save, how] as const,
    );
  };
  return {
    star: page.getByRole("button", { name: /^Star to keep/ }),
    starred: page.getByRole("button", { name: /^Starred/ }),
    refused: page.getByText("The star was not changed.").first(),
    asked,
    answer,
  };
};

test("a star taken off in vain is shown again, with no event to say so", async ({
  page,
}) => {
  const { star, starred, refused, asked, answer } = await openStarred(
    page,
    false,
  );
  await star.click();
  await starred.click();
  await expect(star).toBeVisible();
  // The first is stored, but its event never comes; the second is not.
  await answer(0, "ok");
  await answer(1, "refuse");
  await expect(starred).toBeVisible();
  await expect(star).toHaveCount(0);
  await expect(refused).toBeVisible();
  expect(await asked()).toEqual([true, false]);
});

for (const [when, saved] of [
  ["after", true],
  ["before", false],
] as const)
  test(`an older list that comes ${when} a star is saved leaves it on`, async ({
    page,
  }) => {
    const { star, starred, answer } = await openStarred(page, false);
    type Held = { __hold: boolean; __release?: () => void };
    await page.evaluate(() => {
      (window as unknown as Held).__hold = true;
    });
    // The rows from before are shown while the list loads again.
    await page.locator('p[title="About"]').click();
    await expect(star).toHaveCount(0);
    await page.locator('p[title="Transcribe Files"]').click();
    await star.click();
    if (saved) await answer(0, "ok");
    await page.waitForFunction(() => !!(window as unknown as Held).__release);
    await page.evaluate(() => (window as unknown as Held).__release?.());
    await page.waitForTimeout(200);
    await expect(starred).toBeVisible();
    if (!saved) await answer(0, "ok");
    await page.waitForTimeout(200);
    await expect(starred).toBeVisible();
    await expect(star).toHaveCount(0);
  });

test("a star clicked off and right back on is never taken off", async ({
  page,
}) => {
  const { star, starred, asked } = await openStarred(page, true);
  await starred.click();
  await star.click();
  await expect(starred).toBeVisible();
  // Long enough for one that stays off to be saved.
  await page.waitForTimeout(1500);
  expect(await asked()).toEqual([]);
  await starred.click();
  await expect.poll(asked).toEqual([false]);
});

test("a star put back while it is being taken off ends up on", async ({
  page,
}) => {
  const { star, starred, refused, asked, answer } = await openStarred(
    page,
    true,
  );
  await starred.click();
  await expect.poll(asked).toEqual([false]);
  await star.click();
  await answer(0, "refuse");
  await page.waitForTimeout(200);
  await expect(starred).toBeVisible();
  await expect(refused).toHaveCount(0);
  // It is still stored, so there is nothing more to ask for.
  expect(await asked()).toEqual([false]);

  // When the first goes through, the second puts the star back.
  await starred.click();
  await expect.poll(asked).toEqual([false, false]);
  await star.click();
  await answer(1, "ok");
  // Its event comes while the second is on its way.
  await emitTauriEvent(page, "history-update-payload", {
    action: "toggled",
    id: 1,
    saved: false,
  });
  await expect(starred).toBeVisible();
  await answer(2, "ok");
  await page.waitForTimeout(200);
  await expect(starred).toBeVisible();
  expect(await asked()).toEqual([false, false, true]);
});

test("a star being saved stays on through an edit and a page change", async ({
  page,
}) => {
  const { star, starred, refused, answer } = await openStarred(page, false);
  await star.click();
  // The edit was read before the star was stored.
  await emitTauriEvent(page, "history-update-payload", {
    action: "updated",
    entry: row(1, {
      source_name: "quillon.mp3",
      file_name: "quillon.gwa",
      transcription_text: "zorp flim",
      saved: false,
    }),
  });
  await expect(page.getByText("zorp flim")).toBeVisible();
  await expect(starred).toBeVisible();
  // The list that is read again has no star yet either.
  await page.locator('p[title="About"]').click();
  await expect(starred).toHaveCount(0);
  await page.locator('p[title="Transcribe Files"]').click();
  await page.waitForTimeout(200);
  await expect(starred).toBeVisible();
  await expect(star).toHaveCount(0);
  await answer(0, "refuse");
  await expect(star).toBeVisible();
  await expect(refused).toBeVisible();
});
