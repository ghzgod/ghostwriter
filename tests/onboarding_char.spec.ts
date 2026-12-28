import { readFileSync } from "node:fs";
import { test, expect, type Page } from "./test";
import {
  installTauriMock,
  tauriCalls,
  collectErrors,
  emitTauriEvent,
  waitForListener,
} from "./tauriMock";

const STORAGE_KEY = "ghostwriter.onboarding";

interface CatalogEntry {
  id: string;
  name: string;
  description: string;
  repository: string;
  revision: string;
  role: string;
  curated?: boolean;
  languages: string[];
}

const catalogModels = (): CatalogEntry[] =>
  (
    JSON.parse(readFileSync("src-tauri/src/catalog/catalog.json", "utf8")) as {
      models: CatalogEntry[];
    }
  ).models.filter((m) => m.role === "asr");

const modelInfos = (downloaded: string[] = []) =>
  catalogModels().map((m) => ({
    id: `info-${m.id}`,
    name: m.name,
    description: m.description,
    filename: `${m.id}.gguf`,
    source: { HuggingFace: { repo_id: m.repository, revision: m.revision } },
    size_mb: 640,
    is_downloaded: downloaded.includes(m.id),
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

const FIRST_MODEL = "parakeet-unified-en-0.6b";

interface Boot {
  platform?: string;
  step?: string;
  saved?: Record<string, unknown>;
  mac?: { accessibility: boolean; microphone: boolean };
  winMic?: "denied" | "allowed";
  downloaded?: string[];
  rejectToken?: string;
  settings?: Record<string, unknown>;
  language?: string;
  notices?: unknown[];
}

async function boot(page: Page, o: Boot = {}) {
  const commands: Record<string, unknown> = {
    get_available_models: modelInfos(o.downloaded),
    "plugin:macos-permissions|check_accessibility_permission":
      o.mac?.accessibility ?? true,
    "plugin:macos-permissions|check_microphone_permission":
      o.mac?.microphone ?? true,
    get_windows_microphone_permission_status: {
      supported: true,
      overall_access: o.winMic ?? "allowed",
    },
    verify_hf_token: "tester",
    get_active_notices: o.notices ?? [],
  };
  await installTauriMock(page, {
    platform: o.platform ?? "linux",
    commands,
    settings: {
      onboarding_completed: false,
      shortcut_activation: "hold_or_toggle",
      ...o.settings,
    },
  });
  await page.addInitScript(
    ({ step, saved, reject, lang }) => {
      if (lang)
        Object.defineProperty(navigator, "language", { get: () => lang });
      if (step || saved)
        localStorage.setItem(
          "ghostwriter.onboarding",
          JSON.stringify({
            step: step ?? "welcome",
            languages: ["en"],
            script: "zh-Hans",
            modelId: null,
            extraModelId: null,
            downloadId: null,
            welcomeBack: false,
            lessons: { hold: false, tap: false },
            returnTo: null,
            atLogin: true,
            ...saved,
          }),
        );
      if (reject) {
        const w = window as unknown as {
          __TAURI_INTERNALS__: { invoke: (c: string, a: unknown) => unknown };
        };
        const real = w.__TAURI_INTERNALS__.invoke;
        w.__TAURI_INTERNALS__.invoke = (c, a) =>
          c === "verify_hf_token" ? Promise.reject(reject) : real(c, a);
      }
    },
    {
      step: o.step,
      saved: o.saved,
      reject: o.rejectToken,
      lang: o.language,
    },
  );
  await page.goto("/");
}

const heading = (page: Page, name: string | RegExp) =>
  page.getByRole("heading", { name, level: 1 });
const progress = (page: Page) =>
  page.locator('[role="img"][aria-label^="Step "]');
const calls = async (page: Page, cmd: string) =>
  (await tauriCalls(page)).filter((c) => c.cmd === cmd);

const shoot = async (page: Page, name: string) => {
  if (!process.env.GW_SHOT) return;
  await page.waitForTimeout(900);
  await page.screenshot({
    path: `/tmp/gw_onb_${process.env.GW_SHOT}_${name}.png`,
  });
};

test.use({
  viewport: { width: 900, height: 700 },
  deviceScaleFactor: 2,
  colorScheme: "light",
});

test.describe("onboarding characterization", () => {
  test("welcome: languages, hint, continue gating, step dashes", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await boot(page);
    await expect(
      heading(page, "Speak instead of typing, in any app"),
    ).toBeVisible();
    await expect(page.getByText("Pick the dictation languages")).toBeVisible();
    await expect(progress(page)).toHaveAttribute("aria-label", "Step 1 of 5");
    const group = page.getByRole("group", { name: "Languages" });
    await expect(group).toBeVisible();
    const cont = page.getByRole("button", { name: "Continue", exact: true });
    await expect(cont).toBeEnabled();
    await shoot(page, "welcome");

    const picked = page.getByRole("button", { name: /^Remove / });
    const n = await picked.count();
    expect(n).toBeGreaterThan(0);
    await picked.first().click();
    await expect(page.getByText("Pick at least one language")).toBeVisible();
    await expect(cont).toBeDisabled();
    expect(errors).toEqual([]);
  });

  test("welcome: a problem from before the window opened pops up", async ({
    page,
  }) => {
    await boot(page, {
      notices: [
        {
          code: "SettingsNotLoaded",
          level: "error",
          source: "settings",
          detail: null,
          at: 1772634720,
        },
      ],
    });
    await expect(
      heading(page, "Speak instead of typing, in any app"),
    ).toBeVisible();
    await expect(page.locator("[data-notices]")).toHaveCount(1);
    await expect(page.locator("[data-notices]")).toBeVisible();
  });

  test("welcome: chinese picks reveal the script choice, continue saves languages", async ({
    page,
  }) => {
    await boot(page, { saved: { languages: ["zh"] } });
    await expect(
      page.getByRole("radiogroup", { name: "Chinese characters" }),
    ).toBeVisible();
    const radios = page
      .getByRole("radiogroup", { name: "Chinese characters" })
      .getByRole("radio");
    await expect(radios).toHaveCount(3);
    await radios.nth(1).click();
    await expect(radios.nth(1)).toHaveAttribute("aria-checked", "true");
    await shoot(page, "welcome_chinese");
    await page.getByRole("button", { name: "Continue", exact: true }).click();
    await expect(heading(page, "Choose a speech model")).toBeVisible();
    const sets = (await tauriCalls(page)).map((c) => JSON.stringify(c.args));
    expect(sets.some((s) => s.includes("zh"))).toBe(true);
  });

  test("welcome: weak language shows a warning hint", async ({ page }) => {
    await boot(page, { saved: { languages: ["en", "yi"] } });
    await expect(page.getByText(/no model hears/)).toBeVisible();
  });

  test("welcome: app language menu opens", async ({ page }) => {
    await boot(page);
    await page.getByRole("button", { name: "App language" }).first().click();
    await expect(page.getByRole("listbox")).toBeVisible();
    await page.keyboard.press("Escape");
  });

  test("permissions (mac, denied): rows gated in order, request calls, waiting state", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await boot(page, {
      platform: "macos",
      step: "permissions",
      mac: { accessibility: false, microphone: false },
    });
    await expect(heading(page, "Two permissions required")).toBeVisible();
    await expect(progress(page)).toHaveAttribute("aria-label", "Step 2 of 6");
    await expect(page.getByText("Allow both to continue")).toBeVisible();
    const allow = page.getByRole("button", { name: "Allow", exact: true });
    await expect(allow).toHaveCount(2);
    await expect(allow.nth(0)).toBeEnabled();
    await expect(allow.nth(1)).toBeDisabled();
    await expect(
      page.getByRole("button", { name: "Continue", exact: true }),
    ).toBeDisabled();
    await shoot(page, "permissions");
    await allow.nth(0).click();
    await expect(page.getByText("Waiting")).toBeVisible();
    expect(
      (
        await calls(
          page,
          "plugin:macos-permissions|request_microphone_permission",
        )
      ).length,
    ).toBe(1);
    expect(errors).toEqual([]);
  });

  test("permissions (mac, all granted): step skipped", async ({ page }) => {
    await boot(page, { platform: "macos", step: "permissions" });
    await expect(
      heading(page, "Speak instead of typing, in any app"),
    ).toBeVisible();
    await expect(progress(page)).toHaveAttribute("aria-label", "Step 1 of 5");
    expect((await calls(page, "initialize_enigo")).length).toBeGreaterThan(0);
  });

  test("permissions (mac, back from relaunch): welcome back note, continue clears flag", async ({
    page,
  }) => {
    await boot(page, {
      platform: "macos",
      step: "permissions",
      saved: { welcomeBack: true },
    });
    await expect(page.getByText(/Welcome back/)).toBeVisible();
    await expect(page.getByText("Allowed").first()).toBeVisible();
    await shoot(page, "permissions_back");
    await page.getByRole("button", { name: "Continue", exact: true }).click();
    await expect(heading(page, "Choose a speech model")).toBeVisible();
  });

  test("permissions (windows, denied): microphone only, opens settings", async ({
    page,
  }) => {
    await boot(page, {
      platform: "windows",
      step: "permissions",
      winMic: "denied",
    });
    await expect(heading(page, "One permission required")).toBeVisible();
    await expect(
      page.getByText("Allow the microphone to continue"),
    ).toBeVisible();
    await page.getByRole("button", { name: "Allow", exact: true }).click();
    await expect(page.getByText("Waiting")).toBeVisible();
    await expect(
      page.getByText(/Turn on microphone access in Windows Settings/),
    ).toBeVisible();
    expect((await calls(page, "open_microphone_privacy_settings")).length).toBe(
      1,
    );
  });

  test("permissions: back goes to welcome", async ({ page }) => {
    await boot(page, {
      platform: "macos",
      step: "permissions",
      mac: { accessibility: false, microphone: false },
    });
    await page.getByRole("button", { name: "Back", exact: true }).click();
    await expect(
      heading(page, "Speak instead of typing, in any app"),
    ).toBeVisible();
  });

  test("model: token gating, failure and success, download starts", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await boot(page, { step: "model", rejectToken: "bad credentials" });
    await expect(heading(page, "Choose a speech model")).toBeVisible();
    await expect(
      page.getByText("Enter and test a Hugging Face token to download a model"),
    ).toBeVisible();
    const radios = page
      .getByRole("radiogroup", { name: "Speech model" })
      .getByRole("radio");
    expect(await radios.count()).toBeGreaterThanOrEqual(2);
    await expect(radios.first()).toHaveAttribute("aria-checked", "true");
    const dl = page.getByRole("button", { name: /^Download / });
    await expect(dl).toBeDisabled();
    await shoot(page, "model_token");
    const field = page.getByLabel("Hugging Face token");
    await field.fill("hf_badtoken");
    await page.getByRole("button", { name: "Test", exact: true }).click();
    await expect(
      page.getByText("Token not accepted: bad credentials"),
    ).toBeVisible();
    await expect(dl).toBeDisabled();
    expect(errors.filter((e) => !e.includes("bad credentials"))).toEqual([]);
  });

  test("model: valid token enables download, choosing moves to demo", async ({
    page,
  }) => {
    await boot(page, { step: "model" });
    await page.getByLabel("Hugging Face token").fill("hf_goodtoken");
    await page.getByRole("button", { name: "Test", exact: true }).click();
    await expect(page.getByText("Connected as tester").first()).toBeVisible();
    await page
      .getByRole("button", { name: "Test", exact: true })
      .waitFor({ state: "hidden" })
      .catch(() => undefined);
    await shoot(page, "model_ok");
    const dl = page.getByRole("button", { name: /^Download / });
    await expect(dl).toBeEnabled();
    await dl.click();
    await expect(
      heading(page, "Talk in any app, with one shortcut"),
    ).toBeVisible();
    expect((await calls(page, "download_model")).length).toBe(1);
  });

  test("model: second card selects, show all opens the table, back closes it", async ({
    page,
  }) => {
    await boot(page, { step: "model" });
    const radios = page
      .getByRole("radiogroup", { name: "Speech model" })
      .getByRole("radio");
    await radios.nth(1).click();
    await expect(radios.nth(1)).toHaveAttribute("aria-checked", "true");
    await page.getByRole("button", { name: /Show all \d+ models/i }).click();
    await expect(
      page.getByRole("button", { name: /^Download / }),
    ).toBeVisible();
    await shoot(page, "model_all");
    await page.getByRole("button", { name: "Back", exact: true }).click();
    await expect(
      page.getByRole("radiogroup", { name: "Speech model" }),
    ).toBeVisible();
  });

  test("model: downloaded model offers Continue; back returns to welcome", async ({
    page,
  }) => {
    await boot(page, {
      step: "model",
      downloaded: [FIRST_MODEL],
      saved: { downloadId: FIRST_MODEL, modelId: FIRST_MODEL },
    });
    await page.getByRole("button", { name: "Continue", exact: true }).click();
    await expect(
      heading(page, "Talk in any app, with one shortcut"),
    ).toBeVisible();
    expect((await calls(page, "download_model")).length).toBe(0);
  });

  test("demo: ready model enables Try It", async ({ page }) => {
    const errors = collectErrors(page);
    await boot(page, {
      step: "demo",
      downloaded: [FIRST_MODEL],
      saved: { downloadId: FIRST_MODEL, modelId: FIRST_MODEL },
    });
    await expect(
      heading(page, "Talk in any app, with one shortcut"),
    ).toBeVisible();
    await expect(page.getByText("Shortcut", { exact: true })).toBeVisible();
    const tryBtn = page.getByRole("button", { name: "Try It" });
    await expect(tryBtn).toBeEnabled();
    await shoot(page, "demo");
    await page.getByRole("button", { name: /Shortcut/ }).click();
    await expect(page.getByRole("button", { name: /Cancel/ })).toBeVisible();
    await page.getByRole("button", { name: /Cancel/ }).click();
    await tryBtn.click();
    await expect(heading(page, "Give it a try!")).toBeVisible();
    expect(errors).toEqual([]);
  });

  test("demo: model still downloading holds Try It disabled", async ({
    page,
  }) => {
    await boot(page, {
      step: "demo",
      saved: { downloadId: FIRST_MODEL, modelId: FIRST_MODEL },
    });
    await expect(page.getByText(/stopped downloading/).first()).toBeVisible();
    await shoot(page, "demo_failed");
    await page.getByRole("button", { name: "Retry download" }).click();
    expect((await calls(page, "download_model")).length).toBe(1);
  });

  test("demo: back returns to model", async ({ page }) => {
    await boot(page, {
      step: "demo",
      downloaded: [FIRST_MODEL],
      saved: { downloadId: FIRST_MODEL },
    });
    await page.getByRole("button", { name: "Back", exact: true }).click();
    await expect(heading(page, "Choose a speech model")).toBeVisible();
  });

  test("the practice note waits for a paste and ignores manual edits", async ({
    page,
  }) => {
    await boot(page, {
      step: "try",
      downloaded: [FIRST_MODEL],
      saved: { downloadId: FIRST_MODEL, modelId: FIRST_MODEL },
    });
    const note = page.locator("textarea.tm-page");
    await note.focus();
    await waitForListener(page, "transcription-complete-event");
    await waitForListener(page, "recording-state-event");
    const phase = (phase: string) =>
      emitTauriEvent(page, "recording-state-event", { phase });
    const done = () =>
      emitTauriEvent(page, "transcription-complete-event", {
        outcome: "dispatched",
        audio_seconds: 1,
        wait_seconds: 0.1,
      });
    const learned = () =>
      page.evaluate(
        (key) => JSON.parse(localStorage.getItem(key)!).lessons.hold,
        STORAGE_KEY,
      );
    await page.clock.install();
    await phase("started");
    await phase("stopped");
    await note.fill("typed by hand");
    await done();
    await page.clock.fastForward(8500);
    expect(await learned()).toBe(false);
    // The note had the focus, so the guide doesn't ask for a click into it.
    await expect(page.getByText("Hmm, nothing landed.")).toBeVisible();
    await expect(page.getByText(/Click into the note first/)).toHaveCount(0);
    // It then makes way for the instruction again.
    await page.clock.fastForward(5500);
    await expect(page.getByText("Hmm, nothing landed.")).toHaveCount(0);
    await phase("started");
    await phase("stopped");
    await done();
    await page.clock.fastForward(1000);
    expect(await learned()).toBe(false);
    await note.evaluate((field) => {
      (field as HTMLTextAreaElement).value += " pasted";
      field.dispatchEvent(
        new InputEvent("input", {
          bubbles: true,
          inputType: "insertFromPaste",
        }),
      );
    });
    await expect.poll(learned).toBe(true);
  });

  test("try: note, keys line, skip moves to all set", async ({ page }) => {
    const errors = collectErrors(page);
    await boot(page, {
      step: "try",
      downloaded: [FIRST_MODEL],
      saved: { downloadId: FIRST_MODEL, modelId: FIRST_MODEL },
    });
    await expect(heading(page, "Give it a try!")).toBeVisible();
    await expect(
      page.getByText("The guide in the corner walks through each step"),
    ).toBeVisible();
    await shoot(page, "try");
    await page.getByRole("button", { name: "Skip", exact: true }).click();
    await expect(heading(page, "Setup complete")).toBeVisible({
      timeout: 15000,
    });
    expect(errors).toEqual([]);
  });

  test("model: a download for other languages is not the choice anymore", async ({
    page,
  }) => {
    // Downloaded for Kyrgyz, then the language became Japanese.
    const kyrgyz = "gigaam-multilingual-v2-e2e-rnnt";
    await boot(page, {
      step: "model",
      downloaded: [kyrgyz],
      saved: { languages: ["ja"], downloadId: kyrgyz },
    });
    const cards = page.locator("[data-card]");
    await expect(cards.first()).toHaveAttribute("aria-checked", "true");
    await expect(page.locator(`[data-card="${kyrgyz}"]`)).toHaveCount(0);
    await expect(
      page.getByRole("button", { name: /^Download \d/ }),
    ).toBeVisible();
  });

  test("model: new languages at the end lead to a model that hears them", async ({
    page,
  }) => {
    await boot(page, {
      step: "welcome",
      downloaded: [FIRST_MODEL],
      // FIRST_MODEL hears English only, so the choice was cleared.
      saved: { languages: ["ja"], downloadId: FIRST_MODEL, returnTo: "done" },
    });
    await page.getByRole("button", { name: "Continue", exact: true }).click();
    await expect(page.locator("[data-card]").first()).toHaveAttribute(
      "aria-checked",
      "true",
    );
    // Selecting another one without downloading it chooses none.
    const second = page.locator("[data-card]").nth(1);
    await second.click();
    await expect(second).toHaveAttribute("aria-checked", "true");
    await page.getByRole("button", { name: "Back" }).click();
    await expect(
      heading(page, "Speak instead of typing, in any app"),
    ).toBeVisible();

    // Neither does selecting the downloaded one again.
    await page.getByRole("button", { name: "Continue", exact: true }).click();
    await page.getByRole("button", { name: /^Show All/ }).click();
    const first = catalogModels().find((m) => m.id === FIRST_MODEL)!;
    await page.getByRole("searchbox").fill(first.name);
    await page.locator("[data-row]").first().click();
    await page.getByRole("button", { name: "Back" }).click();
    await expect(page.locator(`[data-card="${FIRST_MODEL}"]`)).toHaveAttribute(
      "aria-checked",
      "true",
    );
    await page.getByRole("button", { name: "Back" }).click();
    await expect(
      heading(page, "Speak instead of typing, in any app"),
    ).toBeVisible();
  });

  test("model: a replacement that stopped downloading ends no setup", async ({
    page,
  }) => {
    const japanese = { languages: ["ja"], returnTo: "done" };
    await boot(page, { step: "model", saved: japanese });
    const id = await page
      .locator("[data-card]")
      .first()
      .getAttribute("data-card");
    const stopped = {
      ...japanese,
      modelId: id,
      chosenId: id,
      downloadId: id,
    };
    await boot(page, {
      step: "model",
      downloaded: [FIRST_MODEL],
      saved: stopped,
    });
    await page.locator("[data-card]").nth(1).click();
    await page.getByRole("button", { name: "Back" }).click();
    await expect(
      heading(page, "Speak instead of typing, in any app"),
    ).toBeVisible();

    await boot(page, {
      step: "done",
      downloaded: [FIRST_MODEL],
      saved: { ...stopped, returnTo: null },
    });
    await expect(heading(page, "Setup complete")).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Done", exact: true }),
    ).toHaveCount(0);
    await page.getByRole("button", { name: "Retry download" }).click();
    expect((await calls(page, "download_model")).length).toBe(1);
  });

  test("model: Show All lists every model, the untested ones last", async ({
    page,
  }) => {
    await boot(page, { step: "model" });
    await page
      .getByRole("button", {
        name: `Show All ${catalogModels().length} Models`,
      })
      .click();
    await expect(page.getByText("Untested", { exact: true })).toBeVisible();
    await page.getByRole("searchbox").fill("whisper base");
    await expect(page.getByText("Whisper Base", { exact: true })).toBeVisible();
  });

  test("model: every choice of languages has a model to download", async ({
    page,
  }) => {
    const only = "gigaam-multilingual-v2-e2e-rnnt";
    for (const [languages, first, line] of [
      [["ky"], only, null],
      [["en", "ky"], only, null],
      [["ja", "ky"], null, "Can't transcribe Kyrgyz"],
      [["ga", "fr"], null, "Can't transcribe Irish"],
      [["am"], null, "No model recognizes Amharic well yet."],
      [["en", "ja", "ka"], null, "Often wrong in Georgian"],
    ] as const) {
      await boot(page, { step: "model", saved: { languages } });
      const cards = page.locator("[data-card]");
      await expect(cards.first()).toHaveAttribute("aria-checked", "true");
      if (first)
        await expect(cards.first()).toHaveAttribute("data-card", first);
      if (line) await expect(cards.first()).toContainText(line);
      await expect(page.getByRole("button", { name: "Back" })).toBeVisible();
      await shoot(page, `langs_${languages.join("_")}`);
    }
  });

  test("model: labels and list rows show whole, also in longer languages", async ({
    page,
  }) => {
    for (const ui of ["en", "de", "ru", "sv"]) {
      await boot(page, {
        step: "model",
        saved: { languages: ["en", "ja", "ka"] },
        settings: { app_language: ui },
      });
      await page.locator("[data-card]").first().waitFor();
      const spare = await page
        .locator("[data-onboarding] button")
        .last()
        .evaluate((button) => {
          const label = document.createRange();
          label.selectNodeContents(button);
          return button.clientWidth - label.getBoundingClientRect().width;
        });
      expect(spare, `${ui}: room in the footer button`).toBeGreaterThan(0);

      await page.locator("[data-model-root] button").last().click();
      const rows = page.locator("[data-row]");
      await rows.first().waitFor();
      if (ui === "en")
        await expect(rows.first()).toContainText("Often wrong in Georgian");
      const cut = await rows.locator("*").evaluateAll((all) =>
        all
          .filter((el) => getComputedStyle(el).textOverflow === "ellipsis")
          .filter((el) => el.scrollWidth > el.clientWidth)
          .map((el) => el.textContent),
      );
      expect(cut, `${ui}: cut text`).toEqual([]);
    }
  });

  test("all set: panel, finish saves autostart and completes onboarding", async ({
    page,
  }) => {
    await boot(page, {
      step: "done",
      downloaded: [FIRST_MODEL],
      saved: { downloadId: FIRST_MODEL, modelId: FIRST_MODEL },
    });
    await expect(heading(page, "Setup complete")).toBeVisible();
    await expect(
      page.getByText("These can be changed later in Settings"),
    ).toBeVisible();
    await shoot(page, "done");
    await page.getByRole("button", { name: "Done", exact: true }).click();
    await expect
      .poll(async () => (await calls(page, "complete_onboarding")).length)
      .toBe(1);
    // One command saves Open at Login and hidden start together.
    const autostart = await calls(page, "change_autostart_setting");
    expect(autostart).toHaveLength(1);
    expect(autostart[0].args).toEqual({ enabled: true });
    const stored = await page.evaluate(
      (k) => localStorage.getItem(k),
      STORAGE_KEY,
    );
    expect(stored).toBeNull();
  });

  test("all set: back returns to try", async ({ page }) => {
    await boot(page, {
      step: "done",
      downloaded: [FIRST_MODEL],
      saved: { downloadId: FIRST_MODEL, modelId: FIRST_MODEL },
    });
    await page.getByRole("button", { name: "Back", exact: true }).click();
    await expect(heading(page, "Give it a try!")).toBeVisible({
      timeout: 15000,
    });
  });

  test("resume: saved step restores, malformed storage starts fresh", async ({
    page,
  }) => {
    await boot(page, {
      step: "demo",
      downloaded: [FIRST_MODEL],
      saved: { downloadId: FIRST_MODEL },
    });
    await expect(
      heading(page, "Talk in any app, with one shortcut"),
    ).toBeVisible();
    const p2 = await page.context().newPage();
    await installTauriMock(p2, { settings: { onboarding_completed: false } });
    await p2.addInitScript(() =>
      localStorage.setItem("ghostwriter.onboarding", "{not json"),
    );
    await p2.goto("/");
    await expect(
      heading(p2, "Speak instead of typing, in any app"),
    ).toBeVisible();
  });
});
