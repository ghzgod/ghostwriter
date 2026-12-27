import { test, expect, type Page } from "./test";
import {
  collectErrors,
  emitTauriEvent,
  installTauriMock,
  setTauriCommand,
  tauriCalls,
  waitForListener,
} from "./tauriMock";

const URL = "/src/unsure/index.html";

const question = {
  id: 7,
  text: "I asked shiv on to send the notes over to the team yesterday",
  start: 8,
  end: 15,
  heard: "shiv on",
  guesses: ["Siobhan", "Shavon", "Sean"],
  preselected: 0,
  context_before: "when I last spoke I asked",
  context_after: "to send the notes over to the team yesterday",
  can_replay: true,
  mic_untrusted: false,
  timeout_ms: 20000,
};

async function open(page: Page, payload: object = question) {
  await installTauriMock(page, { commands: { replay_unsure_clip: 900 } });
  await page.goto(URL);
  await waitForListener(page, "unsure-question");
  await emitTauriEvent(page, "unsure-question", payload);
}

test.describe("Ask when unsure pop-up", () => {
  test.use({ deviceScaleFactor: 2 });

  test("a reused window follows a changed interface language", async ({
    page,
  }) => {
    await open(page);
    await expect(page.getByText("Suggestions", { exact: true })).toBeVisible();
    await setTauriCommand(page, "get_app_settings", { app_language: "de" });
    await emitTauriEvent(page, "unsure-question", { ...question, id: 8 });
    await expect(page.getByText("Vorschläge", { exact: true })).toBeVisible();
  });

  test("renders the context, guesses, usual marker and footer", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await page.setViewportSize({ width: 420, height: 320 });
    await open(page);
    const card = page.getByRole("dialog");
    await expect(card).toBeVisible();
    await expect(page.locator(".uq-span")).toHaveText("shiv on");
    await expect(page.getByRole("option")).toHaveCount(3);
    await expect(page.getByRole("option").first()).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await expect(page.getByText("Usual")).toBeVisible();
    await expect(
      page.getByPlaceholder("Or type the correct word"),
    ).toBeFocused();
    await expect(page.locator(".uq-foot")).toContainText("Hear it");
    await expect(page.getByText("Heard", { exact: true })).toBeVisible();
    await expect(page.getByText("Suggestions", { exact: true })).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("typing clears the guess highlight, since Return uses the text", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 420, height: 320 });
    await open(page);
    await page.keyboard.type("Siobhan,");
    await expect(page.locator('[aria-selected="true"]')).toHaveCount(0);
    await page.getByRole("combobox").fill("");
    await expect(page.getByRole("option").first()).toHaveAttribute(
      "aria-selected",
      "true",
    );
  });

  test("a digit picks a guess: hides first, then answers", async ({ page }) => {
    await open(page);
    await page.getByRole("dialog").waitFor();
    await page.keyboard.press("2");
    await expect
      .poll(async () =>
        (await tauriCalls(page))
          .map((c) => c.cmd)
          .filter((c) => ["hide_unsure_panel", "answer_unsure"].includes(c)),
      )
      .toEqual(["hide_unsure_panel", "answer_unsure"]);
    const answer = (await tauriCalls(page)).find(
      (c) => c.cmd === "answer_unsure",
    );
    expect(answer?.args).toEqual({ id: 7, answer: { Guess: { index: 1 } } });
  });

  test("typed text wins on return, escape keeps what was heard", async ({
    page,
  }) => {
    await open(page);
    await page.getByRole("dialog").waitFor();
    await page.getByPlaceholder("Or type the correct word").fill("Siobhán");
    await page.keyboard.press("Enter");
    await expect
      .poll(
        async () =>
          (await tauriCalls(page)).find((c) => c.cmd === "answer_unsure")?.args,
      )
      .toEqual({ id: 7, answer: { Typed: { text: "Siobhán" } } });
  });

  test("escape keeps", async ({ page }) => {
    await open(page);
    await page.getByRole("dialog").waitFor();
    await page.keyboard.press("Escape");
    await expect
      .poll(
        async () =>
          (await tauriCalls(page)).find((c) => c.cmd === "answer_unsure")?.args,
      )
      .toEqual({ id: 7, answer: "Keep" });
  });

  test("the close button keeps what was heard and hides first", async ({
    page,
  }) => {
    await open(page);
    await page.getByRole("dialog").waitFor();
    const close = page.getByRole("button", { name: "Close" });
    await expect(close).toHaveAttribute("title", "Close");
    const box = await close.boundingBox();
    expect(box?.width).toBeCloseTo(28, 2);
    expect(box?.height).toBeCloseTo(28, 2);
    await close.click();
    await expect
      .poll(async () =>
        (await tauriCalls(page))
          .map((c) => c.cmd)
          .filter((c) => ["hide_unsure_panel", "answer_unsure"].includes(c)),
      )
      .toEqual(["hide_unsure_panel", "answer_unsure"]);
    const answer = (await tauriCalls(page)).find(
      (c) => c.cmd === "answer_unsure",
    );
    expect(answer?.args).toEqual({ id: 7, answer: "Keep" });
  });

  test("the close button is not a drag region and sits clear of the replay button", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 420, height: 320 });
    await open(page);
    await page.getByRole("dialog").waitFor();
    const close = page.getByRole("button", { name: "Close" });
    await expect(close).not.toHaveAttribute("data-tauri-drag-region");
    const c = await close.boundingBox();
    const r = await page.locator(".uq-replay").boundingBox();
    const ctx = await page.locator(".uq-context").boundingBox();
    expect(c && r && ctx).toBeTruthy();
    // The top line (and its replay button) ends before the close button's
    // right edge would run under it, or sits below it.
    expect(
      (ctx?.y ?? 0) >= (c?.y ?? 0) + (c?.height ?? 0) - 2 ||
        (ctx?.x ?? 0) + (ctx?.width ?? 0) <= (c?.x ?? 0),
    ).toBe(true);
  });

  test("with no guesses only the input shows", async ({ page }) => {
    await open(page, { ...question, guesses: [], preselected: null });
    await page.getByRole("dialog").waitFor();
    await expect(page.getByRole("option")).toHaveCount(0);
    await expect(
      page.getByPlaceholder("Or type the correct word"),
    ).toBeFocused();
  });

  test("a dismissal removes the card", async ({ page }) => {
    await open(page);
    await page.getByRole("dialog").waitFor();
    await emitTauriEvent(page, "unsure-dismissed", { id: 7 });
    await expect(page.getByRole("dialog")).toHaveCount(0);
  });

  test("the bar runs over the time the backend reports", async ({ page }) => {
    await open(page);
    await page.getByRole("dialog").waitFor();
    await expect(page.locator(".uq-bar")).toHaveCSS(
      "animation-duration",
      "20s",
    );
  });

  test("return with nothing typed and no guesses keeps what was heard", async ({
    page,
  }) => {
    await open(page, { ...question, guesses: [], preselected: null });
    await page.getByRole("dialog").waitFor();
    await expect(page.getByText("Suggestions")).toHaveCount(0);
    await expect(page.locator(".uq-foot")).not.toContainText("return");
    await page.keyboard.press("Enter");
    await expect
      .poll(
        async () =>
          (await tauriCalls(page)).find((c) => c.cmd === "answer_unsure")?.args,
      )
      .toEqual({ id: 7, answer: "Keep" });
  });

  test("the return hint shows once there is something to use", async ({
    page,
  }) => {
    await open(page, { ...question, guesses: [], preselected: null });
    await page.getByRole("dialog").waitFor();
    await expect(page.locator(".uq-foot")).not.toContainText("Use");
    await page.getByPlaceholder("Or type the correct word").fill("Siobhan");
    await expect(page.locator(".uq-foot")).toContainText("Use");
  });

  test("the card body is a drag region, the rows and input are not", async ({
    page,
  }) => {
    await open(page);
    await page.getByRole("dialog").waitFor();
    await expect(page.getByRole("dialog")).toHaveAttribute(
      "data-tauri-drag-region",
    );
    await expect(page.locator(".uq-context")).toHaveAttribute(
      "data-tauri-drag-region",
    );
    await expect(page.getByRole("option").first()).not.toHaveAttribute(
      "data-tauri-drag-region",
    );
    await expect(page.getByRole("combobox")).not.toHaveAttribute(
      "data-tauri-drag-region",
    );
  });

  test("the sample question ends itself without a backend timer", async ({
    page,
  }) => {
    await open(page, { ...question, id: 2 ** 52, timeout_ms: 400 });
    await page.getByRole("dialog").waitFor();
    await expect
      .poll(
        async () =>
          (await tauriCalls(page)).find((c) => c.cmd === "answer_unsure")?.args,
      )
      .toEqual({ id: 2 ** 52, answer: "Keep" });
  });
});
