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
) => {
  await installTauriMock(page, {
    platform: "linux",
    commands: { get_available_models: onDisk(), ...commands },
    settings: { onboarding_completed: false },
  });
  await page.addInitScript(
    ({ step, model }) => {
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
      w.__TAURI_INTERNALS__.invoke = (c, a) => {
        const answer = real(c, a);
        if (c !== "set_active_model" || left-- <= 0) return answer;
        return new Promise((done, fail) => {
          w.__finishLoad = (works) =>
            works ? done(null) : fail("Failed to load model");
        });
      };
    },
    { step, model: MODEL },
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
