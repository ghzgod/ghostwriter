import { test, expect, type Page } from "./test";
import { installTauriMock } from "./tauriMock";

/**
 * Switching settings pages must draw the new page complete in its first
 * frame. A row that waits for a backend answer before it appears pushes its
 * neighbors a moment later, which reads as a stutter. The browser's own layout
 * shift reports skip anything within 500 ms of a click, so this samples every
 * element's position on every frame instead.
 *
 * The backend answers late, as the real one does, and with values that make
 * every optional row show: a laptop, a two-channel microphone, an old-format
 * model on disk, a battery, and recent dictionary corrections. All invented.
 */
const REALISTIC = {
  "plugin:macos-permissions|check_accessibility_permission": true,
  "plugin:macos-permissions|check_microphone_permission": true,
  is_laptop: true,
  get_microphone_channels: 2,
  get_available_microphones: [
    { index: "0", name: "Default", is_default: true },
    { index: "1", name: "Studio Interface", is_default: false },
  ],
  get_available_output_devices: [
    { index: "0", name: "Default", is_default: true },
  ],
  get_retired_models: [
    {
      id: "legacy-small",
      name: "Legacy Small",
      size_mb: 466,
      replacement_repo: "example/legacy-small",
    },
  ],
  get_power_state: {
    has_battery: true,
    on_battery: true,
    battery_percent: 64,
    os_saver: false,
    tier: "battery",
  },
  get_dictionary_counts: [{ word: "Quillmark", seen: 4, replaced: 2 }],
  get_recent_word_changes: [
    {
      kind: "alias",
      from: "quill mark",
      to: "Quillmark",
      timestamp: Date.now() - 60_000,
      entry_id: 1,
    },
  ],
};

const LATENCY_MS = 60;
/** Long enough for three answers in a row to land, with room to spare. */
const WATCH_MS = 900;

type Rect = [number, number, number, number];
interface Frame {
  title: string;
  items: Record<string, Rect>;
}

const start = async (page: Page, platform: string) => {
  await page.setViewportSize({ width: 1280, height: 900 });
  await installTauriMock(page, {
    platform,
    latencyMs: LATENCY_MS,
    commands: REALISTIC,
    settings: { custom_words: ["Quillmark"] },
  });
  await page.goto("/");
  await expect(
    page.getByRole("heading", { level: 1, name: "General", exact: true }),
    // Every startup answer is delayed, and a busy machine runs slower still.
  ).toBeVisible({ timeout: 20_000 });
  // Let the first page finish loading before the first switch.
  await page.waitForTimeout(WATCH_MS);
};

/** Longest a page's title may take to show after its click. */
const TITLE_WAIT_MS = 5000;

/**
 * Starts recording the position of every heading and control on each frame.
 * It runs until `WATCH_MS` after the page's title first shows, however few
 * frames a slow machine draws.
 */
const startSampling = (page: Page, label: string) =>
  page.evaluate(
    ([label, watchMs, titleWaitMs]) => {
      const w = window as unknown as { __frames: Frame[]; __sampled: boolean };
      w.__frames = [];
      w.__sampled = false;
      const started = performance.now();
      let seenAt: number | null = null;
      const snap = () => {
        const items: Record<string, Rect> = {};
        const nodes = document.querySelectorAll(
          "h1, h2, h3, button, input, select, textarea, [role=switch], [role=img]",
        );
        for (const node of Array.from(nodes)) {
          if (node.closest("nav.sidebar")) continue;
          const r = node.getBoundingClientRect();
          if (r.width === 0 && r.height === 0) continue;
          const name = (
            node.getAttribute("aria-label") ||
            node.textContent ||
            node.getAttribute("placeholder") ||
            ""
          )
            .trim()
            .slice(0, 40);
          const base = `${node.tagName.toLowerCase()} "${name}"`;
          let key = base;
          for (let n = 2; key in items; n++) key = `${base} #${n}`;
          items[key] = [r.x, r.y, r.width, r.height].map(Math.round) as Rect;
        }
        const title = Array.from(document.querySelectorAll("h1"))
          .map((h) => h.textContent?.trim() ?? "")
          .join("|");
        w.__frames.push({ title, items });
        const now = performance.now();
        if (seenAt === null && title.split("|").includes(label)) seenAt = now;
        const until = (seenAt ?? started + titleWaitMs) + watchMs;
        if (now < until) requestAnimationFrame(snap);
        else w.__sampled = true;
      };
      requestAnimationFrame(snap);
    },
    [label, WATCH_MS, TITLE_WAIT_MS] as const,
  );

/**
 * Everything that moved or resized after the frame that first showed the
 * page's title, as "what: from -> to".
 */
const lateMoves = async (page: Page, label: string) => {
  await page.waitForFunction(
    () => (window as unknown as { __sampled: boolean }).__sampled,
    null,
    { timeout: TITLE_WAIT_MS + WATCH_MS * 3 },
  );
  const frames = await page.evaluate(
    () => (window as unknown as { __frames: Frame[] }).__frames,
  );
  const first = frames.findIndex((f) => f.title.split("|").includes(label));
  expect(first, `the ${label} title never appeared`).toBeGreaterThanOrEqual(0);
  const base = frames[first].items;
  const moves = new Set<string>();
  for (const frame of frames.slice(first + 1)) {
    for (const [key, rect] of Object.entries(frame.items)) {
      const was = base[key];
      if (was && was.some((v, i) => Math.abs(v - rect[i]) > 1))
        moves.add(`${key}: ${was.join(",")} -> ${rect.join(",")}`);
    }
  }
  return Array.from(moves);
};

const sidebarLabels = (page: Page) =>
  page
    .locator("nav.sidebar p[title]")
    .evaluateAll((ps) => ps.map((p) => p.getAttribute("title") ?? ""));

for (const platform of ["macos", "linux"]) {
  test.describe(`switching pages on ${platform}`, () => {
    // Every page, watched for a second or more each.
    test.setTimeout(240_000);
    test("every page draws complete in its first frame", async ({ page }) => {
      await start(page, platform);
      const labels = await sidebarLabels(page);
      expect(labels.length).toBeGreaterThan(5);
      const found: string[] = [];
      // Every page, arrived at from the one before it, and General again last.
      for (const label of [...labels.slice(1), labels[0]]) {
        await startSampling(page, label);
        await page.locator(`nav.sidebar p[title="${label}"]`).click();
        for (const move of await lateMoves(page, label))
          found.push(`${label}: ${move}`);
      }
      expect(found).toEqual([]);
    });

    test("a page reached by quick clicks through others draws complete", async ({
      page,
    }) => {
      await start(page, platform);
      const labels = await sidebarLabels(page);
      const found: string[] = [];
      for (const target of labels) {
        // The pages clicked past still have answers in flight when the
        // target opens.
        const past = labels.filter((l) => l !== target).slice(0, 3);
        for (const label of past) {
          await page.locator(`nav.sidebar p[title="${label}"]`).click();
          await page.waitForTimeout(LATENCY_MS / 2);
        }
        await startSampling(page, target);
        await page.locator(`nav.sidebar p[title="${target}"]`).click();
        for (const move of await lateMoves(page, target))
          found.push(`${target}: ${move}`);
      }
      expect(found).toEqual([]);
    });
  });
}
