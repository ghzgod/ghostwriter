import { test, expect, type Page } from "./test";
import {
  DEFAULT_SETTINGS,
  emitTauriEvent,
  installTauriMock,
  tauriCalls,
  waitForListener,
} from "./tauriMock";

const shape = (letters: number) => ({
  letters,
  case: "lower",
  has_digits: false,
  script: "latin",
});

/** A masked trace as the backend sends it; every value is invented. */
const trace = (id: string, at_ms: number, changed: boolean) => ({
  v: 1,
  id,
  at_ms,
  model: "whisper-small",
  language: "model_detected:en",
  audio_ms: 2400,
  decode_ms: 310,
  total_ms: 420,
  settings: {
    close_match_mode: "auto",
    names_by_context: true,
    proofreading: false,
    proofreading_runs_on: "off",
    ask_when_unsure: false,
    ask_sensitivity: "balanced",
    filler_removal: true,
    custom_fillers: false,
    restart_removal: "off",
    spoken_punctuation: true,
    spoken_symbols: true,
    learn_from_edits: false,
    selected_language: "auto",
  },
  words: { W1: shape(6), W2: shape(6) },
  raw_masked: "W1 W2",
  final_masked: changed ? "W1 W3" : "W1 W2",
  steps: [
    {
      name: "Alias",
      ran: true,
      reason: null,
      duration_ms: 1,
      piece: 0,
      changes: changed
        ? [
            {
              kind: "alias",
              from: [{ token: "W2", ...shape(6) }],
              to: [{ token: "W3", ...shape(6) }],
              word_index: 1,
              confidence: 0.41,
              rule: "a3:1f2e",
            },
          ]
        : [],
    },
    {
      name: "Proofreading",
      ran: false,
      reason: "proofreading is off",
      duration_ms: 0,
      piece: 0,
      changes: [],
    },
  ],
});

const TRACES = [
  trace("d2", Date.UTC(2026, 0, 2, 10, 0, 5), true),
  trace("d1", Date.UTC(2026, 0, 2, 9, 59, 0), false),
];

const start = async (page: Page, traces: unknown[] = TRACES) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, {
    commands: {
      get_app_settings: { ...DEFAULT_SETTINGS, debug_mode: true },
      get_default_settings: { ...DEFAULT_SETTINGS },
      get_decision_traces: traces,
      export_decision_log: '{"v":1}\n',
      clear_decision_traces: null,
    },
  });
  await page.goto("/");
  await page.locator('p[title="Debug"]').click();
};

/** The Recent Dictations row, so its buttons are not confused with Live Logs'. */
const panel = (page: Page) =>
  page.locator("div.group\\/row", {
    has: page.getByRole("heading", { name: "Recent Dictations" }),
  });

const list = (page: Page) =>
  page.getByRole("list", { name: "Recent Dictations" });

test.describe("Debug: decision log", () => {
  test("lists each dictation with the steps that changed it", async ({
    page,
  }) => {
    await start(page);
    await expect(
      page.getByRole("heading", { name: "Dictation Decisions" }),
    ).toBeVisible();
    const items = list(page).getByRole("listitem");
    await expect(items).toHaveCount(2);
    await expect(items.nth(0)).toContainText("whisper-small");
    await expect(items.nth(0)).toContainText("1 change: Alias");
    await expect(items.nth(1)).toContainText("No changes");
    await expect(page.getByText("2 dictations")).toBeVisible();
    // The separators take no height, so the last item is as tall as the rest.
    const heights = await items.evaluateAll((els) =>
      els.map((el) => el.getBoundingClientRect().height),
    );
    expect(new Set(heights).size).toBe(1);
  });

  test("copies with text only for the dictations switched on", async ({
    page,
    context,
  }) => {
    await context.grantPermissions(["clipboard-read", "clipboard-write"]);
    await start(page);
    const second = list(page).getByRole("listitem").nth(1);
    await second.getByRole("checkbox").check({ force: true });
    await expect(page.getByText("1 with text")).toBeVisible();
    await panel(page).getByRole("button", { name: "Copy" }).click();
    await expect(
      panel(page).getByRole("button", { name: "Copied" }),
    ).toBeVisible();
    const calls = await tauriCalls(page);
    const exported = calls.filter((c) => c.cmd === "export_decision_log");
    expect(exported[exported.length - 1]?.args).toMatchObject({
      includeTextFor: ["d1"],
    });
  });

  test("refreshes when a dictation is written", async ({ page }) => {
    await start(page, []);
    await expect(page.getByText("No dictations recorded yet.")).toBeVisible();
    const before = (await tauriCalls(page)).filter(
      (c) => c.cmd === "get_decision_traces",
    ).length;
    await waitForListener(page, "decision-trace-written");
    await emitTauriEvent(page, "decision-trace-written", "d3");
    await expect
      .poll(
        async () =>
          (await tauriCalls(page)).filter(
            (c) => c.cmd === "get_decision_traces",
          ).length,
      )
      .toBeGreaterThan(before);
  });

  test("the list keeps its height, so filling it moves nothing below", async ({
    page,
  }) => {
    await start(page, []);
    const box = list(page).or(page.getByText("No dictations recorded yet."));
    await expect(box).toBeVisible();
    const empty = await page
      .getByRole("heading", { name: "Logs", exact: true })
      .boundingBox();
    await start(page);
    await expect(list(page).getByRole("listitem")).toHaveCount(2);
    const full = await page
      .getByRole("heading", { name: "Logs", exact: true })
      .boundingBox();
    expect(full?.y).toBe(empty?.y);
  });

  test("Clear empties the list", async ({ page }) => {
    await start(page);
    await expect(list(page).getByRole("listitem")).toHaveCount(2);
    await panel(page).getByRole("button", { name: "Clear" }).click();
    await expect(page.getByText("No dictations recorded yet.")).toBeVisible();
    const calls = await tauriCalls(page);
    expect(calls.some((c) => c.cmd === "clear_decision_traces")).toBe(true);
  });
});
