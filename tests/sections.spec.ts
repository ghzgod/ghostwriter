import { test, expect, type Page } from "./test";
import {
  collectErrors,
  emitTauriEvent,
  installTauriMock,
  tauriCalls,
  waitForListener,
} from "./tauriMock";

const sidebarItem = (page: Page, label: string) =>
  page.locator(`p[title="${label}"]`);

const heading = (page: Page, name: string) =>
  page.getByRole("heading", { name, exact: true });

interface Section {
  label: string;
  settings?: Record<string, unknown>;
  /** A heading or control that only this section renders. */
  expectVisible: (page: Page) => ReturnType<Page["locator"]>;
}

const SECTIONS: Section[] = [
  { label: "General", expectVisible: (p) => heading(p, "General") },
  { label: "History", expectVisible: (p) => heading(p, "History") },
  {
    label: "Transcribe Files",
    expectVisible: (p) => p.getByRole("button", { name: "Choose Files" }),
  },
  { label: "Dictionary", expectVisible: (p) => heading(p, "Dictionary") },
  { label: "Models", expectVisible: (p) => heading(p, "Models") },
  { label: "Recording", expectVisible: (p) => heading(p, "Recording") },
  { label: "Typing", expectVisible: (p) => heading(p, "Typing") },
  { label: "Appearance", expectVisible: (p) => heading(p, "Appearance") },
  { label: "Beta", expectVisible: (p) => heading(p, "Beta") },
  {
    label: "Proofreading",
    settings: { post_process_enabled: true },
    expectVisible: (p) => heading(p, "Proofreading"),
  },
  {
    label: "Debug",
    settings: { debug_mode: true },
    expectVisible: (p) => heading(p, "Debug"),
  },
  { label: "About", expectVisible: (p) => heading(p, "About") },
];

test.describe("settings sections render", () => {
  for (const section of SECTIONS) {
    test(`${section.label} opens without console errors`, async ({ page }) => {
      const errors = collectErrors(page);
      await installTauriMock(page, { settings: section.settings });
      await page.goto("/");

      const item = sidebarItem(page, section.label);
      await expect(item).toBeVisible();
      await item.click();

      await expect(section.expectVisible(page).first()).toBeVisible();
      expect(errors).toEqual([]);
    });
  }

  test("sidebar always lists Proofreading and hides Debug until it is on", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.goto("/");
    await expect(sidebarItem(page, "General")).toBeVisible();
    await expect(sidebarItem(page, "Proofreading")).toBeVisible();
    await expect(sidebarItem(page, "Debug")).toHaveCount(0);
  });
});

test.describe("keep a copy on the clipboard", () => {
  const toggle = (page: Page) =>
    page
      .locator("div", { hasText: /^Keep a copy on the clipboard/ })
      .getByRole("checkbox")
      .first();

  test("is a switch in the Typing page, off by default, and not in General", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.goto("/");
    await expect(page.getByText("Keep a copy on the clipboard")).toHaveCount(0);

    await sidebarItem(page, "Typing").click();
    await expect(
      page.getByRole("heading", { name: "Typing", level: 1 }),
    ).toBeVisible();
    await expect(page.getByText("Keep a copy on the clipboard")).toBeVisible();
    await expect(toggle(page)).not.toBeChecked();
    await expect(page.getByText("Clipboard Handling")).toHaveCount(0);
  });

  test("Copy Only is explicit when text entry is off", async ({ page }) => {
    await installTauriMock(page, {
      settings: {
        paste_method: "none",
        history_retention: "off",
        clipboard_handling: "dont_modify",
      },
    });
    await page.goto("/");
    await sidebarItem(page, "Typing").click();
    await expect(heading(page, "Send After Dictating")).toHaveCount(0);
    await expect(heading(page, "Add a space after each dictation")).toHaveCount(
      0,
    );
    await expect(page.getByText(/Dictated text is not kept/)).toBeVisible();
    const row = page.locator("div.group\\/row", {
      has: heading(page, "Copy Only"),
    });
    await row.getByRole("checkbox").check({ force: true });
    await expect(page.getByText(/Dictated text is not kept/)).toHaveCount(0);
    await expect(
      heading(page, "Add a space after each dictation"),
    ).toBeVisible();
    await expect(heading(page, "Send After Dictating")).toHaveCount(0);
  });

  test("turning it on sends copy_to_clipboard to the backend", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.goto("/");
    await sidebarItem(page, "Typing").click();
    await toggle(page).check({ force: true });
    await expect(toggle(page)).toBeChecked();

    await expect
      .poll(async () =>
        (await tauriCalls(page)).find(
          (c) => c.cmd === "change_clipboard_handling_setting",
        ),
      )
      .toEqual({
        cmd: "change_clipboard_handling_setting",
        args: { handling: "copy_to_clipboard" },
      });
  });

  test("reads as on when the saved setting is copy_to_clipboard", async ({
    page,
  }) => {
    await installTauriMock(page, {
      settings: { clipboard_handling: "copy_to_clipboard" },
    });
    await page.goto("/");
    await sidebarItem(page, "Typing").click();
    await expect(toggle(page)).toBeChecked();
  });
});

test.describe("when you close the window", () => {
  test("renders in General and choosing Quit sends close_window_action", async ({
    page,
  }) => {
    await installTauriMock(page);
    await page.goto("/");
    await sidebarItem(page, "General").click();
    await expect(page.getByText("When the Window Closes")).toBeVisible();
    await expect(
      page.getByRole("button", { name: /Keep Running in the System Tray/ }),
    ).toBeVisible();

    // The menu closes on any scroll, so bring the button into view first;
    // otherwise the scroll Playwright makes to reach it lands after the click.
    const trigger = page.getByRole("button", {
      name: /Keep Running in the System Tray/,
    });
    await trigger.scrollIntoViewIfNeeded();
    await page.evaluate(
      () => new Promise((r) => requestAnimationFrame(() => r(null))),
    );
    await trigger.click();
    const quit = page.getByRole("option", { name: "Quit Ghostwriter" });
    await expect(quit).toBeVisible();
    await quit.dispatchEvent("click");

    await expect
      .poll(async () =>
        (await tauriCalls(page)).find(
          (c) => c.cmd === "change_close_window_action_setting",
        ),
      )
      .toEqual({
        cmd: "change_close_window_action_setting",
        args: { action: "quit" },
      });
  });
});

test.describe("power saving", () => {
  test("renders in General with the status glyph and choosing Off sends the setting", async ({
    page,
  }) => {
    await installTauriMock(page, {
      commands: {
        get_power_state: {
          has_battery: true,
          on_battery: true,
          battery_percent: 60,
          os_saver: false,
          tier: "battery",
        },
      },
    });
    await page.goto("/");
    await sidebarItem(page, "General").click();
    await expect(page.getByText("Power Saving", { exact: true })).toBeVisible();
    // The state is a glyph beside the title that names itself, not a line of text.
    await expect(
      page.getByRole("img", { name: "On battery, saving power", exact: true }),
    ).toBeVisible();
    await expect(page.getByText("Right now", { exact: false })).toHaveCount(0);

    await page.getByRole("button", { name: "Automatic" }).click();
    await page
      .getByRole("option", { name: "Off", exact: true })
      .last()
      .dispatchEvent("click");

    await expect
      .poll(async () =>
        (await tauriCalls(page)).find(
          (c) => c.cmd === "change_power_saving_setting",
        ),
      )
      .toEqual({
        cmd: "change_power_saving_setting",
        args: { mode: "off" },
      });
  });
});

test.describe("Proofreading asks before downloading a model", () => {
  const model = (id: string, extra: Record<string, unknown> = {}) => ({
    id,
    name: id,
    size: 500_000_000,
    downloaded: false,
    downloading: false,
    partial_progress: null,
    error: null,
    accuracy_error_pct: 5,
    hard_failures: 0,
    ms_30_words: 400,
    license: "MIT",
    is_default: false,
    in_use: false,
    ...extra,
  });

  const downloads = async (page: Page) =>
    (await tauriCalls(page)).filter((c) => c.cmd === "download_cleanup_model");

  const enableCalls = async (page: Page) =>
    (await tauriCalls(page)).filter(
      (c) => c.cmd === "change_post_process_enabled_setting",
    );

  const open = async (
    page: Page,
    models: unknown[],
    settings: Record<string, unknown> = {},
  ) => {
    await installTauriMock(page, {
      commands: { get_cleanup_models: models },
      settings: {
        post_process_enabled: false,
        cleanup_runs_on: "built_in",
        ...settings,
      },
    });
    await page.goto("/");
    await sidebarItem(page, "Proofreading").click();
    await expect(heading(page, "Proofreading").first()).toBeVisible();
  };

  const toggle = (page: Page) =>
    page.getByRole("checkbox").first().click({ force: true });

  const dialog = (page: Page) =>
    page.getByRole("dialog", { name: "Download a Proofreading model?" });

  const none = () => [model("small"), model("big", { is_default: true })];

  test("with no model downloaded it opens the dialog and starts nothing", async ({
    page,
  }) => {
    await open(page, none());
    await toggle(page);
    await expect(dialog(page)).toBeVisible();
    await expect(dialog(page)).toContainText(
      "Proofreading runs on this computer and needs a model. big is",
    );
    expect(await downloads(page)).toEqual([]);
  });

  test("Cancel leaves it off and starts no download", async ({ page }) => {
    await open(page, none());
    await toggle(page);
    await dialog(page).getByRole("button", { name: "Cancel" }).click();
    await expect(dialog(page)).toHaveCount(0);
    await page.waitForTimeout(300);
    expect(await downloads(page)).toEqual([]);
    expect(await enableCalls(page)).toEqual([]);
  });

  test("Download turns it on and starts exactly one download", async ({
    page,
  }) => {
    await open(page, none());
    await toggle(page);
    await dialog(page).getByRole("button", { name: "Download" }).click();
    await expect
      .poll(async () => await downloads(page))
      .toEqual([{ cmd: "download_cleanup_model", args: { modelId: "big" } }]);
    expect((await enableCalls(page)).length).toBe(1);
  });

  test("with a model downloaded it turns on with no dialog", async ({
    page,
  }) => {
    await open(page, [
      model("small"),
      model("big", { is_default: true, downloaded: true, in_use: true }),
    ]);
    await toggle(page);
    await expect.poll(async () => (await enableCalls(page)).length).toBe(1);
    await expect(dialog(page)).toHaveCount(0);
    expect(await downloads(page)).toEqual([]);
  });

  test("with a download already running it turns on with no dialog", async ({
    page,
  }) => {
    await open(page, [
      model("small"),
      model("big", { is_default: true, downloading: true }),
    ]);
    await toggle(page);
    await expect.poll(async () => (await enableCalls(page)).length).toBe(1);
    await expect(dialog(page)).toHaveCount(0);
    expect(await downloads(page)).toEqual([]);
  });

  test("Download on a row shows progress at once and no error", async ({
    page,
  }) => {
    await open(page, none(), { post_process_enabled: true });
    await waitForListener(page, "cleanup-download-progress");
    const row = page.locator('[data-row="big"]');
    await row.getByRole("button", { name: "Download" }).click();
    await expect(row.getByRole("progressbar")).toBeVisible();
    await emitTauriEvent(page, "cleanup-download-progress", {
      model_id: "big",
      downloaded: 210_000_000,
      total: 500_000_000,
      percentage: 42,
      bytes_per_sec: null,
    });
    await expect(row).toContainText("42%");
    await expect(page.getByText("already downloading")).toHaveCount(0);
  });
});

const SAMPLE = "um so the the meeting is on friday no wait monday at three";

test.describe("Test cleanup row", () => {
  const run = async (page: Page, result: unknown) => {
    await installTauriMock(page, {
      commands: { test_cleanup: result, get_cleanup_models: [] },
      settings: { post_process_enabled: true, cleanup_runs_on: "built_in" },
    });
    await page.goto("/");
    await sidebarItem(page, "Proofreading").click();
    await expect(heading(page, "Proofreading").first()).toBeVisible();
    await page.getByRole("button", { name: "Test", exact: true }).click();
  };

  test("shows Passed with the cleaned output", async ({ page }) => {
    await run(page, {
      ok: true,
      output: "So the meeting is on Monday at 3.",
      failure: null,
      ms: 400,
    });
    await expect(page.getByTestId("cleanup-test-status")).toHaveText("Passed");
    await expect(page.getByTestId("cleanup-test-got")).toHaveText(
      "Got: “So the meeting is on Monday at 3.” in 0.4 s",
    );
    await expect(page.getByTestId("cleanup-test-sent")).toHaveText(
      `Sent: “${SAMPLE}”`,
    );
  });

  test("sends the edited text, and clears the result when it changes", async ({
    page,
  }) => {
    await run(page, {
      ok: true,
      output: "Hello.",
      failure: null,
      ms: 1234,
    });
    const input = page.getByRole("textbox", { name: "Text to send" });
    await expect(input).toHaveValue(SAMPLE);
    await expect(page.getByTestId("cleanup-test-got")).toHaveText(
      "Got: “Hello.” in 1.2 s",
    );
    await expect(page.getByRole("button", { name: "Reset" })).toHaveCount(0);

    await input.fill("  uh hello there  ");
    await expect(page.getByTestId("cleanup-test-result")).toHaveCount(0);
    await expect(page.getByTestId("cleanup-test-status")).toHaveText("");
    await expect(page.getByRole("button", { name: "Reset" })).toBeVisible();

    await input.press("Enter");
    await expect(page.getByTestId("cleanup-test-sent")).toHaveText(
      "Sent: “uh hello there”",
    );
    const calls = await tauriCalls(page);
    const last = calls.filter((c) => c.cmd === "test_cleanup").pop();
    expect(last?.args).toEqual({ text: "  uh hello there  " });

    await input.fill("changed again");
    await expect(page.getByTestId("cleanup-test-result")).toHaveCount(0);
    await page.getByRole("button", { name: "Reset" }).click();
    await expect(input).toHaveValue(SAMPLE);
    await expect(page.getByRole("button", { name: "Reset" })).toHaveCount(0);
  });

  test("shows Failed with the reason", async ({ page }) => {
    await run(page, {
      ok: false,
      output: "",
      failure: { kind: "downloading", message: "", percent: 42 },
      ms: 0,
    });
    await expect(page.getByTestId("cleanup-test-sent")).toHaveText(
      `Sent: “${SAMPLE}”`,
    );
    await expect(page.getByTestId("cleanup-test-status")).toHaveText("Failed");
    await expect(
      page.getByText("The model is still downloading, 42% done"),
    ).toBeVisible();
  });

  test("shows Failed when the model sent no text", async ({ page }) => {
    await run(page, {
      ok: false,
      output: "",
      failure: { kind: "no_text", message: "", percent: null },
      ms: 10,
    });
    await expect(page.getByTestId("cleanup-test-status")).toHaveText("Failed");
    await expect(page.getByText("The model sent back no text")).toBeVisible();
  });
});

test.describe("Proofreading power row", () => {
  const power = (has_battery: boolean) => ({
    has_battery,
    on_battery: false,
    battery_percent: has_battery ? 90 : null,
    os_saver: false,
    tier: "full",
  });

  const open = async (
    page: Page,
    runsOn: string,
    hasBattery: boolean,
    extra: Record<string, unknown> = {},
  ) => {
    await installTauriMock(page, {
      commands: {
        get_power_state: power(hasBattery),
        get_cleanup_models: [],
        fetch_cleanup_server_models: [],
        fetch_post_process_models: [],
        change_cleanup_power_setting: null,
      },
      settings: {
        post_process_enabled: true,
        cleanup_runs_on: runsOn,
        ...extra,
      },
    });
    await page.goto("/");
    await sidebarItem(page, "Proofreading").click();
    await expect(heading(page, "Proofreading").first()).toBeVisible();
    // The Proofreading Backend row is always there, so the page has settled.
    await expect(
      page.getByText("Proofreading Backend", { exact: true }),
    ).toBeVisible();
  };

  const row = (page: Page) => page.getByText("Power Source", { exact: true });

  test("shows with this computer on a laptop, defaulting to Any power", async ({
    page,
  }) => {
    await open(page, "built_in", true);
    await expect(row(page)).toBeVisible();
    await expect(
      page.getByRole("button", { name: /, Any Power$/ }),
    ).toBeVisible();
  });

  test("is hidden on a desktop", async ({ page }) => {
    await open(page, "built_in", false);
    await expect(row(page)).toHaveCount(0);
  });

  test("is hidden for your own server", async ({ page }) => {
    await open(page, "own_server", true);
    await expect(row(page)).toHaveCount(0);
  });

  test("is hidden for an online service", async ({ page }) => {
    await open(page, "provider", true, {
      post_process_provider_id: "custom",
      post_process_providers: [
        {
          id: "custom",
          label: "Custom",
          base_url: "http://localhost:1234/v1",
          allow_base_url_edit: true,
          api_format: "openai",
        },
      ],
      post_process_models: { custom: "local-model" },
      post_process_prompts: [
        { id: "p", name: "Improve", prompt: "Clean up:\n${output}" },
      ],
      post_process_selected_prompt_id: "p",
    });
    await expect(row(page)).toHaveCount(0);
  });

  test("choosing an option calls the update command", async ({ page }) => {
    await open(page, "built_in", true);
    await page.getByRole("button", { name: /, Any Power$/ }).click();
    await expect(
      page.getByRole("option", { name: "Plugged in Only" }),
    ).toBeVisible();
    await page.getByRole("option", { name: "Battery only" }).click();
    await expect
      .poll(async () =>
        (await tauriCalls(page)).filter(
          (c) => c.cmd === "change_cleanup_power_setting",
        ),
      )
      .toEqual([
        { cmd: "change_cleanup_power_setting", args: { power: "battery" } },
      ]);
  });

  test("shows the saved choice", async ({ page }) => {
    await open(page, "built_in", true, { cleanup_power: "plugged_in" });
    await expect(
      page.getByRole("button", { name: /, Plugged in Only$/ }),
    ).toBeVisible();
  });
});

test.describe("Models: score language", () => {
  test("adds a language from the dropdown and scores for it", async ({
    page,
  }) => {
    await installTauriMock(page, { settings: { spoken_languages: ["en"] } });
    await page.goto("/");
    await sidebarItem(page, "Models").click();
    await expect(heading(page, "Models")).toBeVisible();

    await page.getByRole("button", { name: "English (US)" }).first().click();
    await expect(
      page.getByRole("option", { name: "English (US)" }),
    ).toBeVisible();
    await page.getByRole("option", { name: "Add Language" }).click();

    // Typed key by key, as a person does: the list filtering under the
    // field is the typing's own result, which a bare fill() doesn't signal.
    await page
      .getByRole("textbox", { name: "Search languages" })
      .pressSequentially("Spanish");
    await page
      .getByRole("button", { name: /Spanish/ })
      .first()
      .click();

    await expect(
      page
        .locator("button[aria-expanded]")
        .filter({ hasText: "Spanish (Latin America)" }),
    ).toBeVisible();
    await expect
      .poll(
        async () =>
          (await tauriCalls(page)).find(
            (c) => c.cmd === "change_spoken_languages_setting",
          )?.args,
      )
      .toEqual({ languages: ["en", "es"] });
  });
});

test.describe("Dictionary: Ask when unsure", () => {
  const openDictionary = async (
    page: Page,
    options: Parameters<typeof installTauriMock>[1] = {},
  ) => {
    // Most tests here need the feature on; it ships off.
    await installTauriMock(page, {
      ...options,
      settings: { ask_when_unsure: true, ...options.settings },
    });
    await page.goto("/");
    await sidebarItem(page, "Dictionary").click();
    await expect(heading(page, "Dictionary")).toBeVisible();
  };

  test("is off on a fresh install", async ({ page }) => {
    await installTauriMock(page);
    await page.goto("/");
    await sidebarItem(page, "Dictionary").click();
    await expect(
      page.getByRole("checkbox", { name: "Ask when unsure" }),
    ).not.toBeChecked();
  });

  test("shows the group first, with the toggle and How Often", async ({
    page,
  }) => {
    await openDictionary(page);
    await expect(page.getByText("Ask when unsure").first()).toBeVisible();
    await expect(
      page.getByRole("checkbox", { name: "Ask when unsure" }),
    ).toBeChecked();
    await expect(page.getByText("How Often")).toBeVisible();
    await expect(page.getByRole("button", { name: /Balanced/ })).toBeEnabled();
  });

  test("How Often is disabled while the toggle is off", async ({ page }) => {
    await openDictionary(page, { settings: { ask_when_unsure: false } });
    await expect(
      page.getByRole("checkbox", { name: "Ask when unsure" }),
    ).not.toBeChecked();
    await expect(page.getByRole("button", { name: /Balanced/ })).toBeDisabled();
  });

  test("shows Answer Time and Card Load Limit with their values", async ({
    page,
  }) => {
    await openDictionary(page);
    await expect(page.getByText("Answer Time")).toBeVisible();
    await expect(page.getByText("Confirmation Card")).toHaveCount(0);
    await expect(page.getByText("Card Load Limit")).toBeVisible();
    await expect(page.getByRole("button", { name: /30 s/ })).toBeEnabled();
    await expect(page.getByRole("button", { name: /2 s/ })).toBeEnabled();
  });

  test("with the toggle off, timing rows are disabled but the card can still be previewed and placed on Appearance", async ({
    page,
  }) => {
    await openDictionary(page, { settings: { ask_when_unsure: false } });
    await expect(page.getByRole("button", { name: /30 s/ })).toBeDisabled();
    await expect(page.getByRole("button", { name: /2 s/ })).toBeDisabled();
    await sidebarItem(page, "Appearance").click();
    await expect(page.getByRole("button", { name: /Centered/ })).toBeEnabled();
    await page.getByRole("button", { name: "Show Sample" }).click();
    await expect
      .poll(async () =>
        (await tauriCalls(page)).filter(
          (c) => c.cmd === "show_sample_unsure_question",
        ),
      )
      .toHaveLength(1);
  });

  // The open pop-up menu is drawn in a portal, as buttons.
  const menuItems = (page: Page) =>
    page.locator("div.fixed.z-\\[60\\] > button");

  test("the pop-ups offer the allowed values and write them", async ({
    page,
  }) => {
    await openDictionary(page);
    const calls = async (cmd: string) =>
      (await tauriCalls(page)).filter((c) => c.cmd === cmd).map((c) => c.args);

    await page.getByRole("button", { name: /30 s/ }).click();
    await expect(menuItems(page)).toHaveText(["10 s", "20 s", "30 s", "1 min"]);
    await menuItems(page).filter({ hasText: "1 min" }).click();
    await expect
      .poll(() => calls("change_unsure_answer_secs_setting"))
      .toEqual([{ seconds: 60 }]);

    await page.getByRole("button", { name: /2 s/ }).click();
    await expect(menuItems(page)).toHaveText(["1 s", "2 s", "3 s", "5 s"]);
    await menuItems(page).filter({ hasText: "5 s" }).click();
    await expect
      .poll(() => calls("change_unsure_card_limit_secs_setting"))
      .toEqual([{ seconds: 5 }]);

    await sidebarItem(page, "Appearance").click();
    await page.getByRole("button", { name: /Centered/ }).click();
    await expect(menuItems(page)).toHaveText([
      "Centered",
      "Beside Ghost Bar",
      "Last Position",
      "Replaces Ghost Bar",
    ]);
    await menuItems(page).filter({ hasText: "Last Position" }).click();
    await expect
      .poll(() => calls("change_unsure_card_position_setting"))
      .toEqual([{ position: "where_left" }]);
  });

  test("Show Sample asks the backend for the sample card", async ({ page }) => {
    await openDictionary(page);
    await sidebarItem(page, "Appearance").click();
    await page.getByRole("button", { name: "Show Sample" }).click();
    await expect
      .poll(async () =>
        (await tauriCalls(page)).filter(
          (c) => c.cmd === "show_sample_unsure_question",
        ),
      )
      .toHaveLength(1);
  });

  test("a learned entry shows its stage glyph and tooltip", async ({
    page,
  }) => {
    await openDictionary(page, {
      commands: {
        get_learned_entries: [
          {
            heard: "shiv on",
            meant: "Siobhan",
            stage: "Auto",
            confirmed: 7,
            rejected: 1,
            mics: ["MacBook Pro Microphone", "AirPods Pro"],
            apps: ["Slack", "Mail"],
          },
        ],
      },
    });
    await expect(page.getByText("Siobhan")).toBeVisible();
    const glyph = page.locator('[data-stage="Auto"]');
    await expect(glyph).toBeVisible();
    await glyph.hover();
    await expect(page.getByRole("tooltip")).toContainText(
      "Fixes it automatically. Chosen: 7. Turned down: 1. Heard on: MacBook Pro Microphone, AirPods Pro. In: Slack, Mail.",
    );
  });

  test.describe("Spoken Punctuation", () => {
    const calls = async (page: Page, cmd: string) =>
      (await tauriCalls(page)).filter((c) => c.cmd === cmd).map((c) => c.args);
    const smiley = { said: "smiley", typed: ":)", spacing: "spaced" };
    const openPunctuation = async (
      page: Page,
      options: Parameters<typeof installTauriMock>[1] = {},
    ) => {
      await openDictionary(page, options);
      await page.getByRole("tab", { name: "Punctuation" }).click();
    };

    test("the group renders with the switch on by default", async ({
      page,
    }) => {
      await openPunctuation(page);
      await expect(heading(page, "Spoken Punctuation")).toBeVisible();
      await expect(
        page.getByRole("checkbox", { name: "Say punctuation" }),
      ).toBeChecked();
      await expect(
        page.getByText(
          "Built-in marks are English. Added marks work in any language.",
        ),
      ).toBeVisible();
      await expect(
        page.getByRole("button", { name: "Add Mark…" }),
      ).toBeEnabled();
    });

    test("the switch writes the setting", async ({ page }) => {
      await openPunctuation(page);
      await page
        .getByRole("checkbox", { name: "Say punctuation" })
        .click({ force: true });
      await expect
        .poll(() => calls(page, "change_spoken_punctuation_setting"))
        .toEqual([{ enabled: false }]);
    });

    test("adding a mark through the dialog writes the list", async ({
      page,
    }) => {
      await openPunctuation(page);
      await page.getByRole("button", { name: "Add Mark…" }).click();
      const add = page
        .getByRole("dialog")
        .getByRole("button", { name: "Add", exact: true });
      await expect(add).toBeDisabled();
      await page.getByPlaceholder("smiley").fill("smiley");
      await expect(add).toBeDisabled();
      await page.getByPlaceholder(":)").fill(":)");
      await expect(add).toBeEnabled();
      await page.getByRole("button", { name: /Joins the Word Before/ }).click();
      await menuItems(page).filter({ hasText: "Stands Alone" }).click();
      await add.click();
      await expect
        .poll(() => calls(page, "update_custom_marks"))
        .toEqual([{ marks: [smiley] }]);
    });

    test("a phrase that is already listed cannot be added again", async ({
      page,
    }) => {
      await openPunctuation(page, { settings: { custom_marks: [smiley] } });
      await page.getByRole("button", { name: "Add Mark…" }).click();
      await page.getByPlaceholder("smiley").fill("  Smiley ");
      await page.getByPlaceholder(":)").fill(":-)");
      await expect(
        page
          .getByRole("dialog")
          .getByRole("button", { name: "Add", exact: true }),
      ).toBeDisabled();
    });

    test("the built-in marks list as rows", async ({ page }) => {
      await openPunctuation(page);
      const rows = page.getByTestId("builtin-mark");
      await expect(rows).toHaveCount(49);
      await expect(rows.first()).toContainText("comma");
      await expect(rows.first()).toContainText(",");
      await expect(
        rows.first().getByRole("button", { name: "Restore comma" }),
      ).toHaveCount(0);
    });

    test("editing a built-in shows its restore icon and sends the edit, and restore clears it", async ({
      page,
    }) => {
      await openPunctuation(page);
      const row = page.getByTestId("builtin-mark").first();
      await row.getByRole("button", { name: "Edit…" }).click();
      const dialog = page.getByRole("dialog");
      await expect(dialog.getByText("Spacing")).toHaveCount(0);
      await dialog.getByPlaceholder(":)").fill(";");
      await dialog.getByRole("button", { name: "Save", exact: true }).click();
      await expect
        .poll(() => calls(page, "update_builtin_mark_edits"))
        .toEqual([
          {
            edits: [{ id: "comma", said: "comma", typed: ";", enabled: true }],
          },
        ]);
      await row.getByRole("button", { name: "Restore comma" }).click();
      await expect
        .poll(() => calls(page, "update_builtin_mark_edits"))
        .toEqual([
          {
            edits: [{ id: "comma", said: "comma", typed: ";", enabled: true }],
          },
          { edits: [] },
        ]);
      await expect(
        row.getByRole("button", { name: "Restore comma" }),
      ).toHaveCount(0);
    });

    test("symbols have a group and a switch of their own", async ({ page }) => {
      await openPunctuation(page);
      await expect(heading(page, "Spoken Symbols")).toBeVisible();
      const row = (text: string) =>
        page.getByTestId("builtin-mark").filter({ hasText: text }).first();
      const say = page.getByRole("checkbox", { name: "Say symbols" });
      await expect(say).toBeChecked();
      await say.click({ force: true });
      await expect
        .poll(() => calls(page, "change_spoken_symbols_setting"))
        .toEqual([{ enabled: false }]);
      await expect(
        row("underscore").getByRole("button", { name: "Edit…" }),
      ).toBeDisabled();
      await expect(
        row("comma").getByRole("button", { name: "Edit…" }),
      ).toBeEnabled();
    });

    test("a symbol's dialog names it, starts in the phrase, and gives the focus back", async ({
      page,
    }) => {
      await openPunctuation(page);
      const edit = page
        .getByTestId("builtin-mark")
        .filter({ hasText: "underscore" })
        .getByRole("button", { name: "Edit…" });
      await edit.focus();
      await page.keyboard.press("Enter");
      await expect(
        page.getByRole("dialog", { name: "Edit Spoken Symbol" }),
      ).toBeVisible();
      await expect(page.getByPlaceholder("smiley")).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(page.getByRole("dialog")).toHaveCount(0);
      await expect(edit).toBeFocused();
    });

    test("an added mark with a built-in's phrase can still be edited", async ({
      page,
    }) => {
      const own = { said: "hashtag", typed: "#", spacing: "after" };
      await openPunctuation(page, { settings: { custom_marks: [own] } });
      await page
        .getByText("Joins the Word After")
        .locator("xpath=ancestor::div[@data-row-size][1]")
        .getByRole("button", { name: "Edit…" })
        .click();
      await page.getByPlaceholder(":)").fill("##");
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect
        .poll(() => calls(page, "update_custom_marks"))
        .toEqual([{ marks: [{ ...own, typed: "##" }] }]);
    });

    test("switching a built-in off sends enabled false", async ({ page }) => {
      await openPunctuation(page);
      await page
        .getByTestId("builtin-mark")
        .first()
        .getByRole("checkbox")
        .click({ force: true });
      await expect
        .poll(() => calls(page, "update_builtin_mark_edits"))
        .toEqual([
          {
            edits: [{ id: "comma", said: "comma", typed: ",", enabled: false }],
          },
        ]);
    });

    test("a built-in phrase cannot be added as a mark, and a custom mark edits in place", async ({
      page,
    }) => {
      await openPunctuation(page, { settings: { custom_marks: [smiley] } });
      await page.getByRole("button", { name: "Add Mark…" }).click();
      await page.getByPlaceholder("smiley").fill("Comma");
      await page.getByPlaceholder(":)").fill("x");
      await expect(
        page
          .getByRole("dialog")
          .getByRole("button", { name: "Add", exact: true }),
      ).toBeDisabled();
      await page
        .getByRole("dialog")
        .getByRole("button", { name: "Cancel" })
        .click();
      await page
        .getByText("smiley", { exact: true })
        .locator("xpath=ancestor::div[@data-row-size][1]")
        .getByRole("button", { name: "Edit…" })
        .click();
      await page.getByPlaceholder(":)").fill(":D");
      await page.getByRole("button", { name: "Save", exact: true }).click();
      await expect
        .poll(() => calls(page, "update_custom_marks"))
        .toEqual([{ marks: [{ ...smiley, typed: ":D" }] }]);
    });

    test("a listed mark shows its phrase, text and spacing, and Remove sends the shorter list", async ({
      page,
    }) => {
      const brk = { said: "break", typed: "\n", spacing: "before" };
      await openPunctuation(page, {
        settings: { custom_marks: [smiley, brk] },
      });
      await expect(page.getByText("smiley", { exact: true })).toBeVisible();
      await expect(page.getByText(":)", { exact: true })).toBeVisible();
      await expect(page.getByText("Stands Alone")).toBeVisible();
      await expect(page.getByText("Line break").last()).toBeVisible();
      await expect(page.getByText("Joins the Word Before")).toBeVisible();
      await page
        .getByRole("button", { name: /^Remove/ })
        .first()
        .click();
      await expect
        .poll(() => calls(page, "update_custom_marks"))
        .toEqual([{ marks: [brk] }]);
    });
  });
});

test.describe("Dictionary: Learn from edits", () => {
  const open = async (page: Page, platform: string) => {
    await installTauriMock(page, {
      platform,
      commands: {
        "plugin:macos-permissions|check_accessibility_permission": true,
        "plugin:macos-permissions|check_microphone_permission": true,
      },
    });
    await page.goto("/");
    await sidebarItem(page, "Dictionary").click();
    await expect(heading(page, "Dictionary")).toBeVisible();
  };

  test("shows on macOS, on by default, and turning it off saves the setting", async ({
    page,
  }) => {
    await open(page, "macos");
    const toggle = page.getByRole("checkbox", { name: "Learn from edits" });
    await expect(toggle).toBeChecked();
    await toggle.click({ force: true });
    await expect
      .poll(async () =>
        (await tauriCalls(page)).find(
          (c) => c.cmd === "change_learn_from_edits_setting",
        ),
      )
      .toEqual({
        cmd: "change_learn_from_edits_setting",
        args: { enabled: false },
      });
  });

  test("is hidden off macOS", async ({ page }) => {
    await open(page, "linux");
    await expect(
      page.getByRole("checkbox", { name: "Learn from edits" }),
    ).toHaveCount(0);
  });
});

interface DictionarySave {
  edit: {
    words?: unknown;
    folders?: {
      after: { name: string; words: string[]; collapsed: boolean }[];
    };
  };
}

test.describe("Dictionary: folders", () => {
  const words = ["Siobhan", "Kubernetes", "Zed"];
  const open = async (page: Page, settings: Record<string, unknown> = {}) => {
    await installTauriMock(page, {
      settings: { custom_words: words, ...settings },
    });
    await page.goto("/");
    await sidebarItem(page, "Dictionary").click();
    await expect(heading(page, "Dictionary")).toBeVisible();
  };
  const folderWrites = async (page: Page) =>
    (await tauriCalls(page))
      .filter((c) => c.cmd === "save_dictionary")
      .map((c) => (c.args as DictionarySave).edit.folders?.after ?? []);
  const row = (page: Page, word: string) =>
    page.locator("div[data-movable]", { hasText: word });

  test("no folders: the list has no folder UI beyond the button", async ({
    page,
  }) => {
    await open(page);
    await expect(page.getByText("Siobhan")).toBeVisible();
    await expect(page.locator("[data-folder]")).toHaveCount(0);
    await expect(page.locator("div[data-movable]")).toHaveCount(0);
    await expect(
      page.getByRole("button", { name: "New Folder" }),
    ).toBeVisible();
  });

  test("create a folder, move a word in with Move To, collapse, delete", async ({
    page,
  }) => {
    await open(page);
    await page.getByRole("button", { name: "New Folder" }).click();
    const name = page.getByRole("textbox", { name: "Folder Name" });
    await expect(name).toBeFocused();
    await expect(name).toHaveValue("New Folder");
    await name.fill("People");
    await name.press("Enter");
    await expect(page.locator('[data-folder="People"]')).toBeVisible();
    expect((await folderWrites(page)).at(-1)).toEqual([
      { name: "People", words: [], collapsed: false },
    ]);
  });

  test("a word's Move To menu ends with New Folder, which files the word in it", async ({
    page,
  }) => {
    await open(page, {
      dictionary_folders: [{ name: "People", words: [], collapsed: false }],
    });
    await page
      .getByRole("button", { name: "Move Siobhan to a folder" })
      .click();
    const items = page.locator("div.fixed.z-\\[60\\] > button");
    await expect(items).toHaveText(["People", "Not in a Folder", "New Folder"]);
    await expect(
      page.locator('div.fixed.z-\\[60\\] > [role="separator"]'),
    ).toHaveCount(1);
    await items.last().click();
    const name = page.getByRole("textbox", { name: "Folder Name" });
    await expect(name).toBeFocused();
    await name.fill("Friends");
    await name.press("Enter");
    expect((await folderWrites(page)).at(-1)).toEqual([
      { name: "People", words: [], collapsed: false },
      { name: "Friends", words: ["Siobhan"], collapsed: false },
    ]);
  });

  test("with no folders, Move To for a selection still offers New Folder", async ({
    page,
  }) => {
    await open(page);
    await page
      .getByRole("checkbox", { name: "Select Siobhan" })
      .click({ force: true });
    await page
      .getByRole("checkbox", { name: "Select Zed" })
      .click({ force: true });
    await page.getByRole("button", { name: "Move To" }).click();
    const items = page.locator("div.fixed.z-\\[60\\] > button");
    await expect(items).toHaveText(["New Folder"]);
    await items.click();
    await page.getByRole("textbox", { name: "Folder Name" }).fill("Mixed");
    await page.getByRole("textbox", { name: "Folder Name" }).press("Enter");
    const last = (await folderWrites(page)).at(-1)!;
    expect(last).toHaveLength(1);
    expect(last[0].name).toBe("Mixed");
    expect([...last[0].words].sort()).toEqual(["Siobhan", "Zed"]);
  });

  test("cancelling a New Folder from Move To files nothing", async ({
    page,
  }) => {
    await open(page, {
      dictionary_folders: [{ name: "People", words: [], collapsed: false }],
    });
    await page
      .getByRole("button", { name: "Move Siobhan to a folder" })
      .click();
    await page.locator("div.fixed.z-\\[60\\] > button").last().click();
    await page.getByRole("textbox", { name: "Folder Name" }).press("Escape");
    expect(await folderWrites(page)).toEqual([]);
    // A folder made later with the toolbar button starts empty.
    await page.getByRole("button", { name: "New Folder", exact: true }).click();
    await page.getByRole("textbox", { name: "Folder Name" }).press("Enter");
    expect((await folderWrites(page)).at(-1)?.[1].words).toEqual([]);
  });

  test("Escape cancels creating a folder", async ({ page }) => {
    await open(page);
    await page.getByRole("button", { name: "New Folder" }).click();
    await page.getByRole("textbox", { name: "Folder Name" }).press("Escape");
    await expect(
      page.getByRole("textbox", { name: "Folder Name" }),
    ).toHaveCount(0);
    expect(await folderWrites(page)).toEqual([]);
  });

  test("Move To files a word, collapse persists, deleting keeps the word", async ({
    page,
  }) => {
    await open(page, {
      dictionary_folders: [
        { name: "People", words: [], collapsed: false },
        { name: "Tech", words: [], collapsed: false },
      ],
    });
    await page
      .getByRole("button", { name: "Move Siobhan to a folder" })
      .click();
    await page.getByRole("option", { name: "People" }).click();
    expect((await folderWrites(page)).at(-1)).toEqual([
      { name: "People", words: ["Siobhan"], collapsed: false },
      { name: "Tech", words: [], collapsed: false },
    ]);
    // The word now sits under People, indented.
    await expect(
      page.locator('[data-folder="People"]').getByText("1"),
    ).toBeVisible();

    await page.getByRole("button", { name: "Collapse People" }).click();
    expect((await folderWrites(page)).at(-1)?.[0]).toEqual({
      name: "People",
      words: ["Siobhan"],
      collapsed: true,
    });
    await expect(page.getByText("Siobhan", { exact: true })).toHaveCount(0);

    await page.locator('[data-folder="People"]').hover();
    await page.getByRole("button", { name: "Delete folder People" }).click();
    expect((await folderWrites(page)).at(-1)).toEqual([
      { name: "Tech", words: [], collapsed: false },
    ]);
    await expect(page.getByText("Siobhan", { exact: true })).toBeVisible();
    expect(
      (await tauriCalls(page)).filter(
        (c) =>
          c.cmd === "save_dictionary" && (c.args as DictionarySave).edit.words,
      ),
    ).toEqual([]);
  });

  test("a folder's words list under it, filed words leave the unfiled list", async ({
    page,
  }) => {
    await open(page, {
      dictionary_folders: [
        { name: "Tech", words: ["kubernetes"], collapsed: false },
        { name: "Closed", words: ["Zed"], collapsed: true },
      ],
    });
    const order = await page
      .locator("[data-folder], div[data-movable]")
      .evaluateAll((els) =>
        els.map((e) => e.getAttribute("data-folder") ?? e.textContent ?? ""),
      );
    // Loose words come first, so a closed folder never looks like it holds them.
    expect(order[0]).toContain("Siobhan");
    expect(order[1]).toBe("Closed");
    expect(order[2]).toBe("Tech");
    expect(order[3]).toContain("Kubernetes");
    expect(order).toHaveLength(4);
  });

  test("double-click renames a folder; empty reverts", async ({ page }) => {
    await open(page, {
      dictionary_folders: [{ name: "Tech", words: [], collapsed: false }],
    });
    await page.locator('[data-folder="Tech"]').getByText("Tech").dblclick();
    const field = page.getByRole("textbox", { name: "Folder Name" });
    await field.fill("");
    await field.press("Enter");
    // The old name stands, so there is nothing to write.
    await expect(field).toHaveCount(0);
    expect(await folderWrites(page)).toEqual([]);
    await page.locator('[data-folder="Tech"]').getByText("Tech").dblclick();
    await page.getByRole("textbox", { name: "Folder Name" }).fill("Code");
    await page.getByRole("textbox", { name: "Folder Name" }).press("Enter");
    expect((await folderWrites(page)).at(-1)?.[0].name).toBe("Code");
  });

  // The app window's native file drop handler takes every HTML drag over the
  // webview: the cursor shows a plus and the drop never reaches the page.
  // Swallowing the same events here keeps a browser run honest.
  const blockHtmlDrag = (page: Page) =>
    page.addInitScript(() => {
      for (const type of ["dragstart", "dragenter", "dragover", "drop"]) {
        window.addEventListener(
          type,
          (e) => {
            e.preventDefault();
            e.stopImmediatePropagation();
          },
          true,
        );
      }
    });

  test("drag a word onto a folder", async ({ page }) => {
    // The tabs above the list push the folder to the window's edge at 720px.
    await page.setViewportSize({ width: 1280, height: 900 });
    await blockHtmlDrag(page);
    await open(page, {
      dictionary_folders: [{ name: "People", words: [], collapsed: false }],
    });
    await row(page, "Siobhan").dragTo(page.locator('[data-folder="People"]'));
    await expect
      .poll(async () => (await folderWrites(page)).at(-1)?.[0].words)
      .toEqual(["Siobhan"]);
    await expect(
      page.getByText("Moved Siobhan to People").last(),
    ).toBeVisible();
  });

  test("dragging shows the word under the pointer; Escape or an empty drop moves nothing", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    await blockHtmlDrag(page);
    await open(page, {
      dictionary_folders: [{ name: "People", words: [], collapsed: false }],
    });
    // Nothing relies on HTML drag and drop, which never drops in the window.
    expect(await page.locator('[draggable="true"]').count()).toBe(0);

    const target = page.locator('[data-folder="People"]');
    const from = (await row(page, "Siobhan")
      .getByText("Siobhan")
      .boundingBox())!;
    const to = (await target.boundingBox())!;
    const dragOver = async () => {
      await page.mouse.move(from.x + 4, from.y + from.height / 2);
      await page.mouse.down();
      await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, {
        steps: 8,
      });
    };

    await dragOver();
    const chip = page.locator("[data-drag-chip]");
    await expect(chip).toHaveText("Siobhan");
    await page.keyboard.press("Escape");
    await expect(chip).toHaveCount(0);
    await page.mouse.up();

    // Let go away from any folder.
    await page.mouse.move(from.x + 4, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(from.x + 4, from.y + 200, { steps: 8 });
    await page.mouse.up();
    await expect(chip).toHaveCount(0);
    expect(await folderWrites(page)).toEqual([]);

    await dragOver();
    await page.mouse.up();
    await expect
      .poll(async () => (await folderWrites(page)).at(-1)?.[0].words)
      .toEqual(["Siobhan"]);
  });

  test("the drag chip stays inside the window at its edges", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 840, height: 640 });
    await blockHtmlDrag(page);
    await open(page, {
      custom_words: ["Supercalifragilisticexpialidocious", "Zed"],
      dictionary_folders: [{ name: "People", words: [], collapsed: false }],
    });
    const from = (await row(page, "Zed").getByText("Zed").boundingBox())!;
    await page.mouse.move(from.x + 4, from.y + from.height / 2);
    await page.mouse.down();
    const chip = page.locator("[data-drag-chip]");
    for (const [x, y] of [
      [835, 300],
      [400, 636],
      [835, 636],
    ]) {
      await page.mouse.move(x, y, { steps: 4 });
      await expect(chip).toBeVisible();
      const box = (await chip.boundingBox())!;
      expect(box.x).toBeGreaterThanOrEqual(0);
      expect(box.y).toBeGreaterThanOrEqual(0);
      expect(box.x + box.width).toBeLessThanOrEqual(840);
      expect(box.y + box.height).toBeLessThanOrEqual(640);
    }
    await page.keyboard.press("Escape");
    await page.mouse.up();
  });

  test("dragging to the window's edge scrolls to a folder below", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 700 });
    await blockHtmlDrag(page);
    const many = Array.from({ length: 30 }, (_, i) => `Word${i + 10}`);
    await open(page, {
      custom_words: ["Aardvark", ...many],
      dictionary_folders: [{ name: "Zoo", words: [], collapsed: false }],
    });
    const target = page.locator('[data-folder="Zoo"]');
    const from = (await row(page, "Aardvark")
      .getByText("Aardvark")
      .boundingBox())!;
    await page.mouse.move(from.x + 4, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(from.x + 4, 696, { steps: 6 });
    await expect
      .poll(async () => {
        const box = await target.boundingBox();
        return box !== null && box.y + box.height < 640;
      })
      .toBe(true);
    const box = (await target.boundingBox())!;
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2, {
      steps: 4,
    });
    await page.mouse.up();
    await expect
      .poll(async () => (await folderWrites(page)).at(-1)?.[0].words)
      .toEqual(["Aardvark"]);
  });

  test("pressing inside a row's open menu never starts a drag", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    await blockHtmlDrag(page);
    await open(page, {
      dictionary_folders: [{ name: "People", words: [], collapsed: false }],
    });
    await row(page, "Siobhan")
      .getByRole("button", { name: /Move Siobhan to a folder/ })
      .click();
    const menu = page.locator('body > div[class*="z-[60]"]').last();
    await expect(menu).toBeVisible();
    const m = (await menu.boundingBox())!;
    await page.mouse.move(m.x + 2, m.y + 2);
    await page.mouse.down();
    await page.mouse.move(m.x + 60, m.y + 80, { steps: 6 });
    await expect(page.locator("[data-drag-chip]")).toHaveCount(0);
    await page.mouse.up();
  });

  test("dragging selected words moves them all and says how many", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1280, height: 900 });
    await blockHtmlDrag(page);
    await open(page, {
      dictionary_folders: [{ name: "People", words: [], collapsed: false }],
    });
    await page.getByRole("checkbox", { name: "Select Siobhan" }).check();
    await page.getByRole("checkbox", { name: "Select Zed" }).check();
    const from = (await row(page, "Zed").getByText("Zed").boundingBox())!;
    const to = (await page.locator('[data-folder="People"]').boundingBox())!;
    await page.mouse.move(from.x + 4, from.y + from.height / 2);
    await page.mouse.down();
    await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, {
      steps: 8,
    });
    await expect(page.locator("[data-drag-chip]")).toHaveText("2 words");
    await page.mouse.up();
    await expect
      .poll(async () =>
        [...((await folderWrites(page)).at(-1)?.[0].words ?? [])].sort(),
      )
      .toEqual(["Siobhan", "Zed"]);
    await expect(
      page.getByText("Moved 2 words to People").last(),
    ).toBeVisible();
  });
});

test.describe("Add a model from a Hugging Face link", () => {
  const GB = 1_000_000_000;
  const cand = (filename: string, extra: Record<string, unknown> = {}) => ({
    filename,
    size_bytes: GB,
    quant: null,
    sha256: null,
    supported: true,
    unsupported_reason: null,
    architecture: "llama",
    model_name: null,
    fit: "fits",
    memory_needed: GB,
    disk_needed: GB,
    disk_ok: true,
    recommended: false,
    ...extra,
  });
  const inspection = (extra: Record<string, unknown>) => ({
    status: "ok",
    repo_id: "owner/model",
    repo_url: "https://huggingface.co/owner/model",
    revision: "abc123",
    gated: false,
    token_set: true,
    candidates: [],
    selected: null,
    memory_total: 16 * GB,
    disk_free: 100 * GB,
    ...extra,
  });

  const open = async (page: Page, result: unknown) => {
    await installTauriMock(page, {
      commands: {
        get_cleanup_models: [
          {
            id: "base",
            name: "Base",
            size: 500_000_000,
            downloaded: true,
            downloading: false,
            partial_progress: null,
            error: null,
            accuracy_error_pct: 5,
            hard_failures: 0,
            ms_30_words: 400,
            license: "MIT",
            is_default: true,
            in_use: true,
            custom: false,
          },
        ],
        inspect_hf_link: result,
      },
      settings: { post_process_enabled: true, cleanup_runs_on: "built_in" },
    });
    await page.goto("/");
    await sidebarItem(page, "Proofreading").click();
    await expect(heading(page, "Proofreading").first()).toBeVisible();
    await page.getByRole("button", { name: "Add from Hugging Face" }).click();
    const field = page.getByLabel("Hugging Face link");
    await field.fill("https://huggingface.co/owner/model");
    await field.press("Enter");
  };

  const download = (page: Page) =>
    page
      .getByRole("dialog")
      .getByRole("button", { name: "Download", exact: true });

  test("preselects the recommended file and blocks an unsupported one", async ({
    page,
  }) => {
    await open(
      page,
      inspection({
        selected: "m-Q4_K_M.gguf",
        candidates: [
          cand("m-Q4_K_M.gguf", { quant: "Q4_K_M", recommended: true }),
          cand("m-F16.gguf", {
            quant: "F16",
            supported: false,
            unsupported_reason: "unknown_architecture",
          }),
        ],
      }),
    );
    const good = page.locator('[role="radio"][data-file="m-Q4_K_M.gguf"]');
    const bad = page.locator('[role="radio"][data-file="m-F16.gguf"]');
    await expect(good).toHaveAttribute("aria-checked", "true");
    await expect(download(page)).toBeEnabled();
    await bad.click();
    await expect(bad).toHaveAttribute("aria-checked", "true");
    await expect(download(page)).toBeDisabled();
    await expect(
      page.getByText("This file isn't supported, so it can't be downloaded."),
    ).toBeVisible();
  });

  test("Cancel calls off a download still being checked", async ({ page }) => {
    await open(
      page,
      inspection({
        selected: "m.gguf",
        candidates: [cand("m.gguf"), cand("other.gguf")],
      }),
    );
    await expect(download(page)).toBeEnabled();
    await page.evaluate(() => {
      const w = window as unknown as {
        __TAURI_INTERNALS__: {
          invoke: (cmd: string, args?: unknown) => Promise<unknown>;
        };
        __answer?: () => void;
      };
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
        if (cmd !== "add_hf_link_model") return invoke(cmd, args);
        await new Promise<void>((done) => (w.__answer = done));
        return { kind: "cleanup", id: "added" };
      };
    });
    await download(page).click();
    // The file being downloaded stays the one that is picked.
    await expect(
      page.locator('[role="radio"][data-file="other.gguf"]'),
    ).toBeDisabled();
    // Checking the link again would call the download off without a word.
    const field = page.getByLabel("Hugging Face link");
    await expect(
      page.getByRole("button", { name: "Check", exact: true }),
    ).toBeDisabled();
    await field.press("Enter");
    await expect(download(page)).toBeVisible();
    expect(
      (await tauriCalls(page)).filter((c) => c.cmd === "inspect_hf_link"),
    ).toHaveLength(1);
    await page.getByRole("button", { name: "Cancel" }).click();
    await page.getByRole("button", { name: "Add from Hugging Face" }).click();
    await field.fill("https://huggingface.co/owner/other");
    await page.evaluate(() =>
      (window as unknown as { __answer: () => void }).__answer(),
    );
    await page.waitForTimeout(300);
    await expect(field).toHaveValue("https://huggingface.co/owner/other");
    expect(
      (await tauriCalls(page)).filter((c) => c.cmd.startsWith("download_")),
    ).toEqual([]);
  });

  test("terms not accepted shows the accept button", async ({ page }) => {
    await open(page, inspection({ status: "needs_terms_accepted" }));
    await expect(
      page.getByRole("button", { name: "Accept Terms on Hugging Face" }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Check Again" }),
    ).toBeVisible();
    await expect(download(page)).toBeDisabled();
  });
});

test("one service's models are not offered while another's list loads", async ({
  page,
}) => {
  const service = (id: string, label: string) => ({
    id,
    label,
    base_url: `http://localhost:1234/${id}`,
    allow_base_url_edit: false,
    api_format: "openai",
  });
  const settings = {
    post_process_enabled: true,
    cleanup_runs_on: "provider",
    post_process_provider_id: "first",
    post_process_providers: [
      service("first", "Quillon"),
      service("second", "Zorblatt"),
    ],
    post_process_models: { first: "vel-one", second: "zorp-one" },
    post_process_api_keys: { first: "vel-key", second: "zorp-key" },
  };
  await installTauriMock(page, {
    settings,
    commands: {
      get_cleanup_models: [],
      fetch_cleanup_server_models: [],
      fetch_post_process_models: ["vel-one", "vel-two"],
    },
  });
  await page.goto("/");
  await sidebarItem(page, "Proofreading").click();
  const model = page.getByRole("button", { name: /vel-one$/ });
  await expect(model).toBeVisible();
  const key = page.getByLabel("API Key", { exact: true });
  await page.getByRole("button", { name: "Show Key" }).click();
  await expect(key).toHaveAttribute("type", "text");

  // The second service never answers.
  await page.evaluate(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __tauriTable: {
        get_app_settings: { post_process_provider_id: string };
      };
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "set_post_process_provider")
        w.__tauriTable.get_app_settings.post_process_provider_id = "second";
      if (cmd === "fetch_post_process_models") await new Promise(() => {});
      return invoke(cmd, args);
    };
  });
  await page.getByRole("button", { name: /Quillon$/ }).click();
  await page.getByRole("option", { name: "Zorblatt" }).click();

  await expect(page.getByRole("button", { name: /Zorblatt$/ })).toBeVisible();
  // Its key was not asked for.
  await expect(key).toHaveValue("zorp-key");
  await expect(key).not.toHaveAttribute("type", "text");
  await expect(page.locator('input[value="zorp-one"]')).toBeVisible();
  await expect(page.getByRole("button", { name: /zorp-one$/ })).toHaveCount(0);
});

test("a model list that arrives while one is typed waits", async ({ page }) => {
  await installTauriMock(page, {
    settings: {
      post_process_enabled: true,
      cleanup_runs_on: "provider",
      post_process_provider_id: "first",
      post_process_providers: [
        {
          id: "first",
          label: "Quillon",
          base_url: "http://localhost:1234/v1",
          allow_base_url_edit: false,
          api_format: "openai",
        },
      ],
      post_process_models: { first: "vel-one" },
    },
    commands: { get_cleanup_models: [], fetch_cleanup_server_models: [] },
  });
  // The list is held back until asked for.
  await page.addInitScript(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __list: () => void;
    };
    const invoke = w.__TAURI_INTERNALS__.invoke;
    const released = new Promise<void>((done) => (w.__list = done));
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd !== "fetch_post_process_models") return invoke(cmd, args);
      await released;
      return ["vel-one", "vel-two"];
    };
  });
  await page.goto("/");
  await sidebarItem(page, "Proofreading").click();
  const field = page.locator('input[value="vel-one"]');
  await field.click();
  await field.press("End");
  await field.pressSequentially("-draft");
  await page.evaluate(() =>
    (window as unknown as { __list: () => void }).__list(),
  );
  await page.waitForTimeout(300);
  const typed = page.getByRole("textbox", { name: "Model" });
  await expect(typed).toHaveValue("vel-one-draft");

  await typed.press("Enter");
  await expect
    .poll(async () =>
      (await tauriCalls(page))
        .filter((c) => c.cmd === "change_post_process_model_setting")
        .map((c) => (c.args as { model: string }).model),
    )
    .toEqual(["vel-one-draft"]);
});
