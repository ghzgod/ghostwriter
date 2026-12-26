import { test, expect, type Page } from "./test";
import { installTauriMock } from "./tauriMock";

/**
 * Every settings row explains itself the same way: an info button after its
 * title. A row given no description has none, so this opens every page, with
 * every Proofreading backend in turn, and lists the rows that lack one.
 */
const start = async (page: Page, settings: Record<string, unknown>) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, {
    platform: "macos",
    commands: {
      "plugin:macos-permissions|check_accessibility_permission": true,
      "plugin:macos-permissions|check_microphone_permission": true,
      is_laptop: true,
      get_microphone_channels: 2,
      get_cleanup_models: [],
      fetch_cleanup_server_models: [],
      fetch_post_process_models: [],
    },
    settings: { debug_mode: true, ...settings },
  });
  await page.goto("/");
  await expect(
    page.getByRole("heading", { level: 1, name: "General", exact: true }),
  ).toBeVisible();
};

/** Titles of the open page's rows that have no info button. */
const rowsWithoutInfo = (page: Page) =>
  page
    .locator("div.group\\/row")
    .evaluateAll((rows) =>
      rows
        .filter(
          (row) =>
            row.querySelector("h3") &&
            !row.querySelector('button[aria-label^="More information"]'),
        )
        .map((row) => row.querySelector("h3")?.textContent?.trim() ?? ""),
    );

for (const runsOn of ["built_in", "own_server", "provider"]) {
  test(`every settings row has an info button (Proofreading on ${runsOn})`, async ({
    page,
  }) => {
    test.setTimeout(120_000);
    await start(page, {
      post_process_enabled: true,
      cleanup_runs_on: runsOn,
      // A custom service, so its Address and API Format rows show too.
      post_process_provider_id: "custom",
      post_process_providers: [
        {
          id: "custom",
          label: "Custom",
          base_url: "http://localhost:8080/v1",
          allow_base_url_edit: true,
        },
      ],
    });
    const labels = await page
      .locator("nav.sidebar p[title]")
      .evaluateAll((ps) => ps.map((p) => p.getAttribute("title") ?? ""));
    const missing: string[] = [];
    for (const label of labels) {
      await page.locator(`nav.sidebar p[title="${label}"]`).click();
      await expect(
        page.getByRole("heading", { level: 1, name: label, exact: true }),
      ).toBeVisible();
      await page.waitForTimeout(200);
      for (const title of await rowsWithoutInfo(page))
        missing.push(`${label}: ${title}`);
    }
    expect(missing).toEqual([]);
  });
}
