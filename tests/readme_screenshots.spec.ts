import { test, expect, type Page } from "./test";
import { everySpeechModel, installModelApp } from "./modelFixtures";
import { installTauriMock, waitForListener } from "./tauriMock";
import { readFileSync } from "node:fs";

// Regenerates the README images from the mocked Tauri IPC, so they show only
// fake demo data. Skipped unless GW_SCREENSHOTS=1 (bun run screenshots).
test.skip(
  process.env.GW_SCREENSHOTS !== "1",
  "README screenshots run only with GW_SCREENSHOTS=1",
);

const OUT = "docs/images";
// The real settings window (MAIN_WINDOW_SIZE in src-tauri/src/utils.rs).
const WINDOW = { width: 880, height: 680 };

test.use({ deviceScaleFactor: 2, colorScheme: "dark" });

const sidebarItem = (page: Page, label: string) =>
  page.locator(`p[title="${label}"]`);

const { version } = JSON.parse(readFileSync("package.json", "utf8")) as {
  version: string;
};

const MAC = {
  "plugin:macos-permissions|check_accessibility_permission": true,
  "plugin:macos-permissions|check_microphone_permission": true,
  // The version being released, so the images match it.
  "plugin:app|version": version,
};

const shot = async (page: Page, name: string) => {
  // Let transitions and fonts settle.
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(600);
  await page.screenshot({ path: `${OUT}/${name}.png` });
};

// The Ghost Bar as it runs: a dictation played through the real overlay in
// front of a made-up terminal app, from live text through Proofreading to the
// paste. Captured at 2x and encoded as a looping animated WebP. Needs ffmpeg
// and img2webp (libwebp) on PATH.
const SCENE = { width: 900, height: 540 };

const TERMINAL_CSS = `
  html, body {
    background: radial-gradient(130% 100% at 50% 0%, #2b3242 0%, #171a21 62%, #121418 100%) !important;
  }
  .ov-stage { z-index: 2; padding-bottom: 22px !important; }
  .todd {
    position: fixed; z-index: 1; top: 22px; left: 44px; right: 44px; height: 352px;
    display: flex; flex-direction: column; border-radius: 10px; overflow: hidden;
    background: #1c1d21; color: #d6d6d9;
    box-shadow: 0 0 0 0.5px rgba(255,255,255,0.14), 0 18px 48px rgba(0,0,0,0.5);
    font: 12.5px/1.55 Menlo, ui-monospace, monospace;
  }
  .todd-bar {
    position: relative; height: 30px; flex: none; display: flex; align-items: center;
    justify-content: center; background: #2a2b30; border-bottom: 0.5px solid #0e0e10;
    font: 600 12px -apple-system, BlinkMacSystemFont, sans-serif; color: #a9a9ae;
  }
  .todd-lights { position: absolute; left: 12px; display: flex; gap: 8px; }
  .todd-lights i { width: 12px; height: 12px; border-radius: 50%; display: block; }
  .todd-body {
    flex: 1; display: flex; flex-direction: column; justify-content: flex-end;
    padding: 14px 18px 12px; white-space: pre-wrap;
  }
  .todd-body p { margin: 0; }
  .todd-dim { color: #85858c; }
  .todd-you { color: #9a9aa1; }
  .todd-dot { color: #6fcf8e; }
  .todd-gap { height: 1.55em; }
  .todd-box {
    margin-top: 12px; padding: 5px 0; border-top: 1px solid #4a4b52;
    border-bottom: 1px solid #4a4b52; display: flex;
  }
  .todd-prompt { color: #d6d6d9; width: 2ch; flex: none; }
  .todd-cursor {
    display: inline-block; width: 0.62em; height: 1.2em; vertical-align: -0.22em;
    background: #d6d6d9; animation: todd-blink 1s steps(1) infinite;
  }
  @keyframes todd-blink { 50% { opacity: 0; } }
  .todd-status { display: flex; justify-content: space-between; margin-top: 6px; }
  .todd-red { color: #e06c75; }
`;

// The layout of a terminal coding assistant; all names and text are made up.
const TERMINAL_HTML = `
  <div class="todd-bar">
    <span class="todd-lights"><i style="background:#ff5f57"></i><i style="background:#febc2e"></i><i style="background:#28c840"></i></span>
    Todd Code
  </div>
  <div class="todd-body">
    <p class="todd-you">&gt; why do big uploads fail on hotel wifi</p>
    <div class="todd-gap"></div>
    <p><span class="todd-dot">●</span> The upload gives up after a single timeout. On a slow connection the
  first timeout comes early, so a retry with a growing wait would fix it.</p>
    <div class="todd-gap"></div>
    <p class="todd-you">&gt; make failed uploads retry instead of giving up</p>
    <div class="todd-gap"></div>
    <p><span class="todd-dot">●</span> Failed uploads now retry after 2, 4 and then 8 seconds, and the
  queue keeps waiting uploads through a restart. All 48 tests pass.</p>
    <div class="todd-gap"></div>
    <p class="todd-dim">✻ Dithered for 41s · done 9:14 AM</p>
    <div class="todd-box"><span class="todd-prompt">❯</span><span><span class="todd-typed"></span><span class="todd-cursor"></span></span></div>
    <div class="todd-status">
      <span class="todd-dim">todd-7 large · medium effort · 58% context left</span>
      <span class="todd-dim">3% until Todd forgets this chat</span>
    </div>
    <p class="todd-red">⏵⏵ trust todd completely on <span class="todd-dim">(shift+tab to cycle)</span></p>
  </div>
`;

// A 2x screenshot of the whole scene takes about 130 ms, too slow for smooth
// motion. So the page's clock runs at a quarter speed while it plays (timers,
// performance.now, animation frames and CSS animations), and the frames are
// played back at real speed.
const SLOW = 0.25;

const slowClock = (f: number) => {
  const realNow = performance.now.bind(performance);
  const realTimeout = window.setTimeout.bind(window);
  const realInterval = window.setInterval.bind(window);
  const realFrame = window.requestAnimationFrame.bind(window);
  const t0 = realNow();
  performance.now = () => t0 + (realNow() - t0) * f;
  window.setTimeout = ((fn: () => void, ms = 0, ...a: unknown[]) =>
    realTimeout(fn, ms / f, ...a)) as typeof window.setTimeout;
  window.setInterval = ((fn: () => void, ms = 0, ...a: unknown[]) =>
    realInterval(fn, ms / f, ...a)) as typeof window.setInterval;
  window.requestAnimationFrame = (cb) => realFrame(() => cb(performance.now()));
};

test("overlay_live", async ({ page }) => {
  test.setTimeout(240000);
  await page.setViewportSize(SCENE);
  await installTauriMock(page, {
    platform: "macos",
    commands: MAC,
    settings: { theme: "dark" },
  });
  await page.goto("/src/overlay/index.html");
  for (const name of [
    "show-overlay",
    "hide-overlay",
    "recording-ready",
    "mic-level",
    "stream-text-event",
    "stream-phase-event",
  ]) {
    await waitForListener(page, name);
  }
  // A made-up terminal app behind the bar, so the paste lands somewhere.
  await page.addStyleTag({ content: TERMINAL_CSS });
  await page.evaluate((html) => {
    const term = document.createElement("div");
    term.className = "todd";
    term.innerHTML = html;
    document.body.prepend(term);
  }, TERMINAL_HTML);
  await page.evaluate(() => document.fonts.ready);
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Animation.enable");
  await cdp.send("Animation.setPlaybackRate", { playbackRate: SLOW });
  await page.evaluate(slowClock, SLOW);

  // Screenshots back to back rather than a CDP screencast: the screencast
  // only gives 1x frames, which look soft on a retina screen.
  const frames: { data: Buffer; at: number }[] = [];
  let playing = true;
  const capture = (async () => {
    while (playing) {
      const start = Date.now();
      const data = await page.screenshot({ caret: "initial" });
      frames.push({ data, at: (start + Date.now()) / 2000 });
    }
  })();

  // The dictation plays inside the page, so its timing doesn't depend on
  // round trips to the test runner. Returns the area the card covered.
  const area = await page.evaluate(async () => {
    const emit = (
      window as unknown as { __emitTauriEvent: (e: string, p: unknown) => void }
    ).__emitTauriEvent;
    const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));
    const box = { left: Infinity, top: Infinity, right: 0, bottom: 0 };
    let tracking = true;
    const track = () => {
      const card = document.querySelector(".scard");
      if (card) {
        const r = card.getBoundingClientRect();
        if (r.width > 0) {
          box.left = Math.min(box.left, r.left);
          box.top = Math.min(box.top, r.top);
          box.right = Math.max(box.right, r.right);
          box.bottom = Math.max(box.bottom, r.bottom);
        }
      }
      if (tracking) requestAnimationFrame(track);
    };
    requestAnimationFrame(track);

    // A voice: louder on stressed words, quiet in the pause between sentences.
    let loud = 0;
    const mic = setInterval(() => {
      const t = performance.now() / 1000;
      emit(
        "mic-level",
        Array.from({ length: 16 }, (_, i) =>
          Math.max(
            0.04,
            loud *
              (0.45 +
                0.35 * Math.sin(t * 9 + i * 1.7) +
                0.2 * Math.sin(t * 23 + i)),
          ),
        ),
      );
    }, 50);

    // What the recognizer reports as it hears more: settled words, then a
    // guess for the last few that it may still revise ("test" becomes
    // "tests"). The speaker corrects themselves partway; Proofreading applies
    // the correction before the paste.
    const spoken =
      "Rename the fetch user helper to load profile, no wait, load account, and update the tests.";
    const steps: [string, string, number][] = [
      ["", "Rename the", 0.8],
      ["Rename the", "fetch user", 0.9],
      ["Rename the fetch user", "helper to", 0.8],
      ["Rename the fetch user helper to", "load profile,", 0.9],
      ["Rename the fetch user helper to load profile,", "", 0.15],
      ["Rename the fetch user helper to load profile,", "no wait,", 0.9],
      [
        "Rename the fetch user helper to load profile, no wait,",
        "load account,",
        0.8,
      ],
      [
        "Rename the fetch user helper to load profile, no wait, load account,",
        "and update the test",
        0.9,
      ],
      // The pause after the last word settles it, so the whole sentence shows
      // before the bar collapses to working.
      [spoken, "", 0.1],
    ];
    const pasted =
      "Rename the fetch user helper to load account and update the tests.";

    await wait(300);
    emit("show-overlay", "streaming");
    await wait(350);
    emit("recording-ready");
    loud = 0.7;
    await wait(500);
    for (const [committed, tentative, level] of steps) {
      loud = level;
      emit("stream-text-event", { committed, tentative });
      await wait(level < 0.2 ? 650 : 480);
    }
    // Hold on the finished sentence long enough to read it.
    await wait(1400);
    loud = 0.05;
    // Key up: the final pass, then Proofreading, then the bar goes and the
    // edited text is pasted where the cursor was.
    emit("stream-phase-event", { phase: "working", kind: "transcribing" });
    emit("stream-text-event", { committed: spoken, tentative: "" });
    await wait(1000);
    emit("stream-phase-event", { phase: "working", kind: "polishing" });
    await wait(1500);
    clearInterval(mic);
    emit("hide-overlay", null);
    await wait(240);
    const typed = document.querySelector(".todd-typed");
    if (typed) typed.textContent = pasted;
    await wait(2600);
    tracking = false;
    return box;
  });
  playing = false;
  await capture;
  expect(area.right).toBeGreaterThan(0);

  const fs = await import("node:fs");
  const os = await import("node:os");
  const path = await import("node:path");
  const { execFileSync } = await import("node:child_process");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "gw-overlay-"));
  try {
    // Hold each captured frame until the next one, back at real speed, then
    // resample to 30 fps.
    const list: string[] = [];
    frames.forEach((f, i) => {
      const file = path.join(dir, `in_${String(i).padStart(4, "0")}.png`);
      fs.writeFileSync(file, f.data);
      const next = frames[i + 1]?.at ?? f.at + 0.4 / SLOW;
      const held = (next - f.at) * SLOW;
      list.push(`file '${file}'`, `duration ${Math.max(0.001, held)}`);
    });
    list.push(list[list.length - 2]);
    fs.writeFileSync(path.join(dir, "list.txt"), list.join("\n"));
    execFileSync("ffmpeg", [
      "-hide_banner",
      "-loglevel",
      "error",
      "-f",
      "concat",
      "-safe",
      "0",
      "-i",
      path.join(dir, "list.txt"),
      "-vf",
      "fps=30",
      path.join(dir, "out_%04d.png"),
    ]);
    const out = fs
      .readdirSync(dir)
      .filter((f) => f.startsWith("out_"))
      .sort()
      .flatMap((f) => ["-d", "33", path.join(dir, f)]);
    execFileSync("img2webp", [
      "-loop",
      "0",
      "-min_size",
      // Lossless: lossy frames leave faint ghosts of the larger card behind.
      "-lossless",
      "-m",
      "6",
      ...out,
      "-o",
      `${OUT}/overlay_live.webp`,
    ]);
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
});

test("models", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  await installModelApp(page, {
    commands: { get_available_models: everySpeechModel() },
    settings: { debug_mode: false },
  });
  await page.goto("/");
  await sidebarItem(page, "Models").click();
  await expect(page.locator("[data-row]").first()).toBeVisible();
  await shot(page, "models");
});

test("dictionary", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  await installModelApp(page, {
    commands: MAC,
    settings: {
      theme: "dark",
      debug_mode: false,
      dictionary_folders: [
        {
          name: "Work",
          words: ["Kubernetes", "PostgreSQL", "Tailwind"],
          collapsed: false,
          icon: "💻",
        },
        { name: "People", words: ["Nguyen"], collapsed: false, icon: "👥" },
      ],
      custom_words: [
        "Kubernetes",
        "PostgreSQL",
        "Seaglass",
        "Nguyen",
        "Tailwind",
      ],
      word_aliases: [
        { word: "Kubernetes", heard: ["cooper netties"] },
        { word: "PostgreSQL", heard: ["post grass"] },
        { word: "Seaglass", heard: ["sea glass"] },
      ],
      dictionary_meta: [
        { word: "Kubernetes", priority: "high", origin: null, added_at: null },
        {
          word: "PostgreSQL",
          priority: "medium",
          origin: null,
          added_at: null,
        },
        { word: "Seaglass", priority: "medium", origin: null, added_at: null },
        { word: "Nguyen", priority: "medium", origin: null, added_at: null },
        { word: "Tailwind", priority: "low", origin: null, added_at: null },
      ],
    },
  });
  await page.goto("/");
  await sidebarItem(page, "Dictionary").click();
  await expect(page.getByText("Kubernetes").first()).toBeVisible();
  // Scroll the word list up under the title.
  await page
    .getByText("Custom Words", { exact: true })
    .evaluate((el) => el.scrollIntoView({ block: "start" }));
  await shot(page, "dictionary");
});

test("ghost_edit", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  await installModelApp(page, { settings: { debug_mode: false } });
  await page.goto("/");
  await sidebarItem(page, "Proofreading").click();
  await expect(page.locator('[data-row="c-use"]')).toBeVisible();
  await shot(page, "ghost_edit");
});

test("history", async ({ page }) => {
  await page.setViewportSize(WINDOW);
  const now = Math.floor(Date.now() / 1000);
  const entry = (id: number, ago: number, text: string, ms: number) => ({
    id,
    file_name: "",
    timestamp: now - ago,
    saved: false,
    title: `Recording ${id}`,
    transcription_text: text,
    post_processed_text: null,
    post_process_prompt: null,
    post_process_requested: false,
    source_name: null,
    language: "en",
    language_source: null,
    word_changes: [],
    duration_ms: ms,
  });
  await installModelApp(page, {
    commands: {
      ...MAC,
      get_history_entries: {
        entries: [
          entry(
            1,
            300,
            "Can you send me the file when you get a chance? I want to look it over tonight.",
            5200,
          ),
          entry(
            2,
            3600,
            "Remind me to book the dentist for Thursday morning and pick up the parcel on the way home.",
            6100,
          ),
          entry(
            3,
            9000,
            "The meeting moved to three o'clock, so let's push the review to tomorrow.",
            4300,
          ),
          entry(
            4,
            90000,
            "Add oat milk, tomatoes and a loaf of sourdough to the shopping list.",
            3900,
          ),
        ],
        has_more: false,
      },
    },
    settings: { theme: "dark", history_limit: 25, debug_mode: false },
  });
  await page.goto("/");
  await sidebarItem(page, "History").click();
  await expect(page.getByText("oat milk")).toBeVisible();
  await shot(page, "history");
});
