import { readFileSync } from "node:fs";
import { test, expect, type Page } from "./test";
import {
  DEFAULT_SETTINGS,
  emitTauriEvent,
  installTauriMock,
  setTauriCommand,
  tauriCalls,
  waitForListener,
} from "./tauriMock";

const MODEL = "parakeet-unified-en-0.6b";

interface Entry {
  id: string;
  name: string;
  description: string;
  repository: string;
  revision: string;
  role: string;
  languages: string[];
}

/** Every speech model of the catalog, all of them on disk. */
const onDisk = () =>
  (
    JSON.parse(readFileSync("src-tauri/src/catalog/catalog.json", "utf8")) as {
      models: Entry[];
    }
  ).models
    .filter((m) => m.role === "asr")
    .map((m) => ({
      id: `info-${m.id}`,
      name: m.name,
      description: m.description,
      filename: `${m.id}.gguf`,
      source: { HuggingFace: { repo_id: m.repository, revision: m.revision } },
      size_mb: 640,
      is_downloaded: true,
      is_downloading: false,
      partial_size: 0,
      accuracy_score: 0.8,
      speed_score: 0.8,
      supports_translation: false,
      is_recommended: false,
      supported_languages: m.languages,
      supports_language_selection: true,
      is_custom: false,
      supports_streaming: false,
      supports_language_detection: false,
    }));

/** Setup at `step`. The first load waits for `finishLoad`; others work. */
const open = async (
  page: Page,
  step: "demo" | "done",
  commands: Record<string, unknown> = {},
  // The app leaves the first question about the loaded model unanswered.
  statusFails: false | "refused" | "silent" = false,
) => {
  await installTauriMock(page, {
    platform: "linux",
    commands: { get_available_models: onDisk(), ...commands },
    settings: { onboarding_completed: false },
  });
  await page.addInitScript(
    ({ step, model, statusFails }) => {
      localStorage.setItem(
        "ghostwriter.onboarding",
        JSON.stringify({
          step,
          languages: ["en"],
          modelId: model,
          chosenId: model,
          downloadId: model,
        }),
      );
      const w = window as unknown as {
        __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => unknown };
        __finishLoad: (works: boolean) => void;
      };
      const real = w.__TAURI_INTERNALS__.invoke;
      let left = 1;
      let unanswered = statusFails !== false;
      w.__TAURI_INTERNALS__.invoke = (c, a) => {
        const answer = real(c, a);
        if (c === "get_model_load_status" && unanswered) {
          unanswered = false;
          return statusFails === "silent"
            ? new Promise(() => {})
            : Promise.reject(new Error("no answer"));
        }
        if (c !== "set_active_model" || left-- <= 0) return answer;
        return new Promise((done, fail) => {
          w.__finishLoad = (works) =>
            works ? done(null) : fail("Failed to load model");
        });
      };
    },
    { step, model: MODEL, statusFails },
  );
  await page.goto("/");
};

const raiseLoadFailed = async (page: Page) => {
  const notice = {
    code: "ModelLoadFailed",
    source: "model",
    level: "error",
    detail: "Parakeet: Failed to load model",
    at: 1_790_000_000,
  };
  await emitTauriEvent(page, "notices-changed", {
    notices: [notice],
    raised: notice,
  });
};

/** What the app does while it loads: it names the model as selected first, and
 * reports a failure before the load itself comes back. */
const finishLoad = async (page: Page, works: boolean) => {
  await expect.poll(() => loads(page)).toBe(1);
  await waitForListener(page, "model-state-changed");
  await waitForListener(page, "notices-changed");
  await setTauriCommand(page, "get_current_model", `info-${MODEL}`);
  await setTauriCommand(page, "get_app_settings", {
    ...DEFAULT_SETTINGS,
    onboarding_completed: false,
    selected_model: `info-${MODEL}`,
  });
  await emitTauriEvent(page, "model-state-changed", {
    event_type: "loading_started",
    model_id: `info-${MODEL}`,
    model_name: null,
    error: null,
  });
  await expect(
    page.getByRole("status").filter({ hasText: /^Loading/ }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: /^(Try It|Done)$/ }),
  ).toBeDisabled();
  if (!works) await raiseLoadFailed(page);
  await page.evaluate(
    (w) =>
      (
        window as unknown as { __finishLoad: (works: boolean) => void }
      ).__finishLoad(w),
    works,
  );
};

const loads = async (page: Page) =>
  (await tauriCalls(page)).filter((c) => c.cmd === "set_active_model").length;

test.use({ viewport: { width: 900, height: 700 } });

for (const [step, next] of [
  ["demo", "Try It"],
  ["done", "Done"],
] as const)
  test(`setup goes on from ${step} only with a model that loaded`, async ({
    page,
  }) => {
    await open(page, step);
    await expect(
      page.getByRole("status").filter({ hasText: /^Loading/ }),
    ).toBeVisible();
    const row = page.locator(".tp-row").last();
    const top = () => row.evaluate((e) => (e as HTMLElement).offsetTop);
    const topBefore = step === "done" ? await top() : 0;
    await finishLoad(page, false);
    await expect(
      page.getByRole("status").filter({ hasText: "Failed to Load Model" }),
    ).toBeVisible();
    // The line on the screen says it, so no pop-up covers the title.
    await expect(page.locator("[data-notices]")).toHaveCount(0);
    if (step === "done") expect(await top()).toBe(topBefore);
    await expect(page.getByRole("button", { name: next })).toHaveCount(0);
    expect(await loads(page)).toBe(1);

    await page.getByRole("button", { name: "Try Again" }).focus();
    await page.keyboard.press("Enter");
    await expect(page.getByRole("button", { name: next })).toBeEnabled();
    await expect(page.getByRole("button", { name: next })).toBeFocused();
    expect(await loads(page)).toBe(2);
  });

for (const [step, next] of [
  ["demo", "Try It"],
  ["done", "Done"],
] as const)
  test(`${step} waits for the model to load, and nothing moves`, async ({
    page,
  }) => {
    await open(page, step);
    const button = page.getByRole("button", { name: next });
    await expect(button).toBeDisabled();
    await expect(
      page.getByRole("status").filter({ hasText: /^Loading/ }),
    ).toBeVisible();
    const before = await button.boundingBox();
    const row = page.locator(".tp-row").last();
    // Its place in the panel, which still scales in.
    const top = () => row.evaluate((e) => (e as HTMLElement).offsetTop);
    const topBefore = step === "done" ? await top() : 0;
    await finishLoad(page, true);
    await expect(button).toBeEnabled();
    expect(await loads(page)).toBe(1);
    expect(await button.boundingBox()).toEqual(before);
    if (step === "done") expect(await top()).toBe(topBefore);

    // Nothing on the screen says that a later load failed.
    await raiseLoadFailed(page);
    await expect(page.locator("[data-notices]")).toContainText(
      "Failed to Load Model",
    );
  });

for (const [step, next] of [
  ["demo", "Try It"],
  ["done", "Done"],
] as const)
  test(`${step} says nothing about a model that was loaded already`, async ({
    page,
  }) => {
    await page.addInitScript(() => {
      const said: string[] = [];
      (window as unknown as { said: string[] }).said = said;
      new MutationObserver(() => {
        const text = document.body?.innerText ?? "";
        if (/Loading|is ready/.test(text)) said.push(text);
      }).observe(document, { childList: true, subtree: true });
    });
    await open(page, step, {
      get_current_model: `info-${MODEL}`,
      get_model_load_status: {
        is_loaded: true,
        current_model: `info-${MODEL}`,
      },
    });
    await expect(page.getByRole("button", { name: next })).toBeEnabled();
    expect(await loads(page)).toBe(0);
    expect(
      await page.evaluate(() => (window as unknown as { said: string[] }).said),
    ).toEqual([]);
  });

test("another model can be picked when one doesn't load", async ({ page }) => {
  await open(page, "demo");
  await finishLoad(page, false);
  await expect(page.getByRole("button", { name: "Try Again" })).toBeVisible();
  await page.getByRole("button", { name: "Back" }).click();
  await expect(
    page.getByRole("heading", { level: 1, name: /model/i }),
  ).toBeVisible();
});

const send = (
  page: Page,
  event_type: string,
  model: { id: string; name: string } | null,
) =>
  emitTauriEvent(page, "model-state-changed", {
    event_type,
    model_id: model?.id ?? "",
    model_name: model?.name ?? null,
    error: null,
  });

/** The tray menu switches to `model`, and it loads. */
const pickInTray = async (page: Page, model: { id: string; name: string }) => {
  await setTauriCommand(page, "get_current_model", model.id);
  await send(page, "loading_started", model);
};

const others = onDisk().filter((m) => m.id !== `info-${MODEL}`);
const curated = others.find((m) => m.name === "Whisper Large v3") ?? others[0];
const uncurated = others.find((m) => m.name === "Whisper Tiny English")!;

for (const [step, next] of [
  ["demo", "Try It"],
  ["done", "Done"],
] as const) {
  const loadingOf = (page: Page, name: string) =>
    page.getByRole("status").filter({ hasText: `Loading ${name}` });

  for (const other of [curated, uncurated])
    test(`${step} waits for ${other.name} picked in the tray menu`, async ({
      page,
    }) => {
      await open(page, step);
      await finishLoad(page, true);
      const button = page.getByRole("button", { name: next });
      await expect(button).toBeEnabled();
      await pickInTray(page, other);
      await expect(loadingOf(page, other.name)).toBeVisible();
      await expect(button).toBeDisabled();
      await send(page, "loading_completed", other);
      await expect(button).toBeEnabled();
      await expect(page.getByText(other.name).first()).toBeVisible();
      // It is loaded already, and the first one isn't put back.
      expect(await loads(page)).toBe(1);
    });

  test(`${step} goes on with a tray pick after its own model failed`, async ({
    page,
  }) => {
    await open(page, step);
    await finishLoad(page, false);
    await expect(page.getByRole("button", { name: "Try Again" })).toBeVisible();
    // The app goes back to the model it had, which is no pick.
    await send(page, "selection_changed", null);
    await expect(page.getByRole("button", { name: "Try Again" })).toBeVisible();
    await pickInTray(page, uncurated);
    await expect(loadingOf(page, uncurated.name)).toBeVisible();
    await send(page, "loading_completed", uncurated);
    await expect(page.getByRole("button", { name: next })).toBeEnabled();
    expect(await loads(page)).toBe(1);
  });

  test(`${step} says when a tray pick doesn't load, and tries it again`, async ({
    page,
  }) => {
    await open(page, step);
    await finishLoad(page, true);
    await expect(page.getByRole("button", { name: next })).toBeEnabled();
    await pickInTray(page, curated);
    await send(page, "loading_failed", curated);
    await setTauriCommand(page, "get_current_model", `info-${MODEL}`);
    await emitTauriEvent(page, "model-state-changed", {
      event_type: "selection_changed",
      model_id: `info-${MODEL}`,
      model_name: null,
      error: null,
    });
    await expect(
      page.getByRole("status").filter({ hasText: "Failed to Load Model" }),
    ).toBeVisible();
    await page.getByRole("button", { name: "Try Again" }).click();
    await expect(page.getByRole("button", { name: next })).toBeEnabled();
    const asked = (await tauriCalls(page))
      .filter((c) => c.cmd === "set_active_model")
      .map((c) => (c.args as { modelId: string }).modelId);
    expect(asked).toEqual([`info-${MODEL}`, curated.id]);
  });

  test(`${step} says when a loaded model doesn't load again, and tries it`, async ({
    page,
  }) => {
    await open(page, step);
    await finishLoad(page, true);
    const own = { id: `info-${MODEL}`, name: "" };
    const button = page.getByRole("button", { name: next });
    await expect(button).toBeEnabled();
    // Unloaded from the tray menu, it is loaded afresh for a dictation.
    await setTauriCommand(page, "get_model_load_status", {
      is_loaded: false,
      current_model: null,
    });
    await send(page, "unloaded", null);
    await send(page, "loading_started", own);
    await expect(button).toBeEnabled();
    await send(page, "loading_failed", own);
    await expect(
      page.getByRole("status").filter({ hasText: "Failed to Load Model" }),
    ).toBeVisible();
    await expect(button).toHaveCount(0);
    await page.getByRole("button", { name: "Try Again" }).click();
    await expect(button).toBeEnabled();
    expect(await loads(page)).toBe(2);

    // The next dictation can load it as well.
    await send(page, "loading_failed", own);
    await expect(page.getByRole("button", { name: "Try Again" })).toBeVisible();
    await send(page, "loading_started", own);
    await send(page, "loading_completed", own);
    await expect(button).toBeEnabled();
    expect(await loads(page)).toBe(2);
  });

  test(`${step} goes on with a tray pick after its download stopped`, async ({
    page,
  }) => {
    await open(page, step, {
      get_available_models: onDisk().map((m) =>
        m.id === `info-${MODEL}` ? { ...m, is_downloaded: false } : m,
      ),
    });
    await expect(
      page.getByRole("button", { name: "Retry Download" }),
    ).toBeVisible();
    await waitForListener(page, "model-state-changed");
    await pickInTray(page, uncurated);
    await send(page, "loading_completed", uncurated);
    await expect(page.getByRole("button", { name: next })).toBeEnabled();
    expect(await loads(page)).toBe(0);
  });
}

/** The box of every row and button, to compare. */
const places = (page: Page) =>
  page.evaluate(() =>
    [...document.querySelectorAll(".tp, .tp-row, .tp-name")].map((el) => {
      const { top, bottom } = el.getBoundingClientRect();
      return [el.className.split(" ")[0], Math.round(top), Math.round(bottom)];
    }),
  );

for (const works of [true, false])
  test(`the last page keeps still for a tray pick that ${works ? "loads" : "doesn't load"}`, async ({
    page,
  }) => {
    // Loaded all along, so there is no line about it.
    await open(page, "done", {
      get_current_model: `info-${MODEL}`,
      get_model_load_status: {
        is_loaded: true,
        current_model: `info-${MODEL}`,
      },
    });
    const panel = page.locator(".tp");
    await expect(panel.getByText("Ready", { exact: true })).toBeVisible();
    const button = page.getByRole("button", { name: /^(Done|Try Again)$/ });
    const hint = page.getByText("These can be changed later in Settings");
    await page.waitForTimeout(600);
    const before = await places(page);
    const hintBefore = await hint.boundingBox();
    await pickInTray(page, uncurated);
    await expect(
      panel.getByRole("status").filter({ hasText: "Loading…" }),
    ).toBeVisible();
    await expect(button).toBeDisabled();
    expect(await places(page)).toEqual(before);
    await send(page, works ? "loading_completed" : "loading_failed", uncurated);
    await expect(button).toBeEnabled();
    await expect(
      panel.getByText(works ? "Ready" : "Model Error", {
        exact: true,
      }),
    ).toBeVisible();
    expect(await places(page)).toEqual(before);
    expect(await hint.boundingBox()).toEqual(hintBefore);
  });

test("the own pick waits for a tray load, and wins over it", async ({
  page,
}) => {
  await open(page, "demo");
  await finishLoad(page, true);
  await expect(page.getByRole("button", { name: "Try It" })).toBeEnabled();
  await pickInTray(page, curated);
  await page.getByRole("button", { name: "Back" }).click();
  const row = page.getByRole("radio", { name: /Parakeet Unified/ }).first();
  await row.click();
  await page.getByRole("button", { name: /^Continue$/ }).click();
  // The app takes one load at a time.
  await expect(page.getByRole("button", { name: "Try It" })).toBeDisabled();
  expect(await loads(page)).toBe(1);
  await send(page, "loading_completed", curated);
  await expect(page.getByRole("button", { name: "Try It" })).toBeEnabled();
  expect(await loads(page)).toBe(2);
});

for (const [how, title] of [
  ["refused", "refuses"],
  ["silent", "never answers"],
] as const) {
  test(`a question the app ${title} is a failed load, and Try Again goes on`, async ({
    page,
  }) => {
    const commands = {
      get_current_model: `info-${MODEL}`,
      get_model_load_status: {
        is_loaded: true,
        current_model: `info-${MODEL}`,
      },
    };
    await open(page, "done", commands, how);
    // Setup gives the app five seconds to answer.
    await expect(
      page.getByRole("status").filter({ hasText: "Failed to Load Model" }),
    ).toBeVisible({ timeout: 10_000 });
    const done = page.getByRole("button", { name: "Done" });
    await expect(done).toHaveCount(0);
    await page.getByRole("button", { name: "Try Again" }).click();
    await expect(done).toBeEnabled();
    // The model was in use all along: nothing is loaded a second time.
    expect(await loads(page)).toBe(0);
  });
}
