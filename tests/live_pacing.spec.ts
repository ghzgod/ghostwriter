// Live text pacing in the Ghost Bar. Preview updates arrive in bursts (the
// decoder is slow now and then); the overlay must still flow the text in
// letter by letter, only once a word has settled, and scroll to the newest
// line smoothly. The flow checks run on Playwright's simulated clock, so they
// do not depend on how fast the CI runner is. A second, real-time test watches
// for long tasks and layout shift.
import { mkdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { test, expect, type Page } from "@playwright/test";
import {
  collectErrors,
  emitTauriEvent,
  installTauriMock,
  tauriCalls,
  waitForListener,
} from "./tauriMock";

const OVERLAY_URL = "/src/overlay/index.html";
const FRAME_MS = 16;
// The longest update gap in the scenario, the settle delay, the line height
// of the live text, and the most letters one frame may bring in.
const MAX_GAP_MS = 3000;
const SETTLE_MS = 100;
const LINE_PX = 18;
const MAX_CHARS_PER_FRAME = 6;
const FLUSH_MS = 150;

const WORDS = (
  "alpha bravo charlie delta echo foxtrot golf hotel india juliet kilo lima " +
  "mike november oscar papa quebec romeo sierra tango uniform victor whiskey " +
  "xray yankee zulu amber birch cedar dune ember fjord grove harbor island " +
  "jungle knoll lagoon meadow nebula orchard prairie quarry ridge summit"
).split(" ");

const run = (from: number, to: number) => WORDS.slice(from, to);

// Each update is the whole text so far, as the backend sends it. Update 5
// arrives after the earlier words are all on screen and revises the last one
// (a word swapped in place); the final text revises it once more.
const U1 = run(0, 8);
const U2 = [...run(0, 7), "novembers", ...run(8, 16)];
const U3 = [...U2.slice(0, 14), "oscars", "papas", ...run(16, 24)];
const U4 = [...U3, ...run(24, 32)];
const U5 = [...U4.slice(0, -1), "summits", ...run(32, 40)];
const FINAL = [...U5.slice(0, -1), "summit."];

interface Update {
  at: number;
  words: string[];
}
// Gaps of 0.3 s, 3 s, 0.4 s and 2.5 s.
const UPDATES: Update[] = [
  { at: 0, words: U1 },
  { at: 300, words: U2 },
  { at: 3300, words: U3 },
  { at: 3700, words: U4 },
  { at: 6200, words: U5 },
];
const STOP_AT = 6600;
const FINAL_AT = 6650;
const HIDE_AT = 6900;

const asEvent = (words: string[]) => ({
  committed: words.slice(0, -3).join(" "),
  tentative: words.slice(-3).join(" "),
});

async function openOverlay(page: Page) {
  await installTauriMock(page);
  await page.goto(OVERLAY_URL);
  for (const name of [
    "show-overlay",
    "hide-overlay",
    "mic-level",
    "stream-text-event",
    "stream-phase-event",
  ]) {
    await waitForListener(page, name);
  }
}

/** In-page: how many words the live text shows, and the words themselves. */
const READ_WORDS = `(() => {
  const paced = document.querySelector(".stext-cap p .paced");
  if (paced) {
    return [...paced.querySelectorAll(".wt")].map((e) => (e.textContent || "").trim());
  }
  const out = [];
  document
    .querySelectorAll(".stext-cap p .committed, .stext-cap p .tentative")
    .forEach((e) => out.push(...(e.textContent || "").split(/\\s+/).filter(Boolean)));
  return out;
})()`;

interface Frame {
  t: number;
  words: string[];
  /** Letters fully opaque, and the sum of every letter's opacity. */
  full: number;
  ink: number;
  /** The live text's scrollTop. */
  top: number;
}

/** Drives the whole scenario on the simulated clock and records every frame. */
async function driveScenario(page: Page) {
  await page.clock.install({ time: 0 });
  await page.evaluate(`(() => {
    const w = window;
    w.__frames = [];
    w.__marks = [];
    const read = () => ${READ_WORDS};
    w.__read = read;
    const measure = () => {
      let full = 0;
      let ink = 0;
      document.querySelectorAll(".stext-cap p .paced .wt .ch").forEach((c) => {
        const o = c.style.opacity === "" ? 1 : parseFloat(c.style.opacity);
        ink += o;
        if (o >= 1) full++;
      });
      const cap = document.querySelector(".stext-cap");
      return { full, ink, top: cap ? cap.scrollTop : 0 };
    };
    const loop = () => {
      w.__frames.push({ t: performance.now(), words: read(), ...measure() });
      requestAnimationFrame(loop);
    };
    requestAnimationFrame(loop);
  })()`);
  const mark = (name: string, event: string, payload: unknown) =>
    page.evaluate(
      ([n, e, p]) => {
        const w = window as unknown as {
          __marks: { t: number; name: string }[];
          __emitTauriEvent: (e: string, p: unknown) => void;
        };
        w.__marks.push({ t: performance.now(), name: n as string });
        w.__emitTauriEvent(e as string, p);
      },
      [name, event, payload] as const,
    );

  await mark("show", "show-overlay", "streaming");
  await page.clock.runFor(100);
  await mark("ready", "recording-ready", null);
  const base = await page.evaluate(() => performance.now());

  const queue: { at: number; fire: () => Promise<void> }[] = [
    ...UPDATES.map((u, i) => ({
      at: u.at,
      fire: () => mark(`update${i + 1}`, "stream-text-event", asEvent(u.words)),
    })),
    {
      at: STOP_AT,
      fire: () =>
        mark("stop", "stream-phase-event", {
          phase: "working",
          kind: "transcribing",
        }),
    },
    {
      at: FINAL_AT,
      fire: () => mark("final", "stream-text-event", asEvent(FINAL)),
    },
    { at: HIDE_AT, fire: () => mark("hide", "hide-overlay", null) },
  ];
  // Step to each event's time on the page's own simulated clock, so the
  // frame grid never drifts from the scenario times.
  for (const next of queue) {
    const now = (await page.evaluate(() => performance.now())) - base;
    if (next.at > now) await page.clock.runFor(Math.ceil(next.at - now));
    await next.fire();
  }
  await page.clock.runFor(300);
  const { frames, marks } = await page.evaluate(() => {
    const w = window as unknown as {
      __frames: Frame[];
      __marks: { t: number; name: string }[];
    };
    return { frames: w.__frames, marks: w.__marks };
  });
  const rel = (t: number) => Math.round(t - base);
  return {
    frames: frames.map((f) => ({ ...f, t: rel(f.t) })),
    marks: marks.map((m) => ({ t: rel(m.t), name: m.name })),
  };
}

interface Summary {
  maxFullInFrameBeforeStop: number;
  maxInkJumpBeforeStop: number;
  maxScrollStepBeforeStop: number;
  longestStallMs: number;
  updates: { name: string; at: number; words: number }[];
  lastInkAt: number;
}

function summarize(frames: Frame[], marks: { t: number; name: string }[]) {
  const at = (name: string) => marks.find((m) => m.name === name)?.t ?? 0;
  const stop = at("stop");
  const firstUpdate = at("update1");
  const lastUpdate = at("update5");
  let maxFull = 0;
  let maxInk = 0;
  let maxScroll = 0;
  let longest = 0;
  let lastGrow: number | null = null;
  let lastInkAt = 0;
  for (let i = 1; i < frames.length; i++) {
    const grew = frames[i].ink - frames[i - 1].ink;
    if (frames[i].t < stop) {
      maxFull = Math.max(maxFull, frames[i].full - frames[i - 1].full);
      maxInk = Math.max(maxInk, Math.abs(grew));
      maxScroll = Math.max(
        maxScroll,
        Math.abs(frames[i].top - frames[i - 1].top),
      );
    }
    if (grew <= 0) continue;
    if (frames[i].t >= firstUpdate && frames[i].t <= lastUpdate + 1500) {
      if (lastGrow !== null)
        longest = Math.max(longest, frames[i].t - lastGrow);
      lastGrow = frames[i].t;
    }
    lastInkAt = frames[i].t;
  }
  return {
    maxFullInFrameBeforeStop: maxFull,
    maxInkJumpBeforeStop: maxInk,
    maxScrollStepBeforeStop: maxScroll,
    longestStallMs: longest,
    updates: UPDATES.map((u, i) => ({
      name: `update${i + 1}`,
      at: at(`update${i + 1}`),
      words: u.words.length,
    })),
    lastInkAt,
  } satisfies Summary;
}

function dump(
  frames: Frame[],
  marks: { t: number; name: string }[],
  summary: Summary,
) {
  const file = process.env.LIVE_PACING_OUT;
  if (!file) return;
  mkdirSync(path.dirname(file), { recursive: true });
  writeFileSync(
    file,
    JSON.stringify(
      {
        scenario:
          "updates at 0, 0.3, 3.3, 3.7, 6.2 s (gaps 0.3 s, 3 s, 0.4 s, 2.5 s), 8 new words each; stop 6.6 s, final text 6.65 s, hide 6.9 s; simulated clock, 16 ms frames",
        summary,
        marks,
        frames: frames.map((f) => [f.t, f.words.length, f.ink, f.top]),
      },
      null,
      1,
    ),
  );
}

test.describe("live text pacing", () => {
  test("settled words flow in letter by letter on a simulated clock", async ({
    page,
  }) => {
    const errors = collectErrors(page);
    await openOverlay(page);
    const { frames, marks } = await driveScenario(page);
    const summary = summarize(frames, marks);
    dump(frames, marks, summary);

    // Every frame while dictating brings in a few letters at most, however
    // bursty the updates are. The flush at the end of the dictation is exempt.
    expect(summary.maxFullInFrameBeforeStop).toBeLessThanOrEqual(
      MAX_CHARS_PER_FRAME,
    );
    // The head eases: the summed opacity never jumps by more than a few
    // letters between two frames.
    expect(summary.maxInkJumpBeforeStop).toBeLessThanOrEqual(
      MAX_CHARS_PER_FRAME,
    );
    // The longest stall in the flow: one update gap plus the settle delay
    // (plus a frame each side).
    expect(summary.longestStallMs).toBeLessThanOrEqual(
      MAX_GAP_MS + SETTLE_MS + 2 * FRAME_MS + 500,
    );
    // While pinned, the text never scrolls more than one line in a frame.
    expect(summary.maxScrollStepBeforeStop).toBeLessThanOrEqual(LINE_PX);
    // A burst is spread out, not shown at once: nothing is visible before
    // the settle delay, and 8 new words are far from done a frame after it.
    const at = (name: string) => marks.find((m) => m.name === name)!.t;
    const inkAt = (t: number) =>
      frames.filter((f) => f.t <= t).at(-1)?.ink ?? 0;
    expect(inkAt(at("update1") + SETTLE_MS - FRAME_MS)).toBe(0);
    expect(inkAt(at("update1") + SETTLE_MS + 3 * FRAME_MS)).toBeLessThan(
      U1.join(" ").length / 2,
    );
    // The last word of an update is not shown before it settles.
    const beforeUpdate2 = frames.filter((f) => f.t < at("update2")).at(-1)!;
    expect(beforeUpdate2.words).not.toContain(U1.at(-1));
    expect(errors).toEqual([]);
  });

  test("a revised last word is swapped in place, earlier words untouched", async ({
    page,
  }) => {
    await openOverlay(page);
    const { frames, marks } = await driveScenario(page);
    const at = (name: string) => marks.find((m) => m.name === name)!.t;
    // After update 5 settles, the revised word replaced the old one at the
    // same index and everything before it is unchanged.
    const settled = frames.filter((f) => f.t < at("stop")).at(-1)!;
    expect(settled.words.slice(0, U4.length - 1)).toEqual(U4.slice(0, -1));
    expect(settled.words[U4.length - 1]).toBe("summits");
    // No frame ever showed the old word beside a word that came after it:
    // the swap never grew or shifted the list.
    const swapFrame = frames.find(
      (f) => f.t >= at("update5") && f.words[U4.length - 1] === "summits",
    )!;
    expect(swapFrame.words.length).toBeGreaterThanOrEqual(U4.length);
    for (const f of frames) {
      const w = f.words;
      for (let i = 0; i < Math.min(w.length, U5.length) - 2; i++) {
        // Words other than the revised ones, once shown, never change.
        const want = [U5, U4, U3, U2, U1].some((u) => u[i] === w[i]);
        expect(want).toBe(true);
      }
    }
  });

  test("the end of the dictation flushes the backlog within 150 ms and never delays hide", async ({
    page,
  }) => {
    await openOverlay(page);
    await page.clock.install({ time: 0 });
    await emitTauriEvent(page, "show-overlay", "streaming");
    await page.clock.runFor(100);
    const many = Array.from({ length: 30 }, (_, i) => `w${i}`);
    await emitTauriEvent(page, "stream-text-event", asEvent(many));
    await page.clock.runFor(200);
    const before = await page.evaluate(`${READ_WORDS}`);
    expect((before as string[]).length).toBeLessThanOrEqual(29);
    const opaque = () =>
      page.evaluate(() => {
        const chars = [...document.querySelectorAll(".paced .wt .ch")];
        return {
          total: chars.length,
          full: chars.filter(
            (c) => (c as HTMLElement).style.opacity in { "": 1, "1": 1 },
          ).length,
        };
      });
    const mid = await opaque();
    expect(mid.full).toBeLessThan(mid.total);
    await emitTauriEvent(page, "stream-phase-event", {
      phase: "working",
      kind: "transcribing",
    });
    await page.clock.runFor(FLUSH_MS + FRAME_MS);
    const after = (await page.evaluate(`${READ_WORDS}`)) as string[];
    expect(after).toEqual(many);
    const end = await opaque();
    expect(end.full).toBe(end.total);
    // Hiding is immediate: no pacing timer holds the overlay or any command.
    await emitTauriEvent(page, "stream-phase-event", {
      phase: "listening",
      kind: null,
    });
    await emitTauriEvent(page, "stream-text-event", asEvent([...many, "x1"]));
    const callsBefore = (await tauriCalls(page)).length;
    await emitTauriEvent(page, "hide-overlay");
    await expect(page.locator(".ov-stage")).toHaveCount(0);
    await page.clock.runFor(OVERLAY_FADE_SLACK);
    expect((await tauriCalls(page)).length - callsBefore).toBeLessThan(3);
  });

  for (const reduced of [false, true]) {
    test(`fades ${reduced ? "are dropped" : "run"} with reduced motion ${reduced ? "on" : "off"}`, async ({
      page,
    }) => {
      await page.emulateMedia({
        reducedMotion: reduced ? "reduce" : "no-preference",
      });
      await openOverlay(page);
      await page.clock.install({ time: 0 });
      await emitTauriEvent(page, "show-overlay", "streaming");
      await page.clock.runFor(100);
      await emitTauriEvent(page, "stream-text-event", asEvent(run(0, 7)));
      await page.clock.runFor(SETTLE_MS + 2 * FRAME_MS);
      // The first six words are in the text; the last one has not settled.
      expect(await page.locator(".paced .wt").count()).toBe(6);
      const lastLetter = () =>
        page.evaluate(() => {
          const chars = document.querySelectorAll(".paced .wt .ch");
          const o = (chars[chars.length - 1] as HTMLElement).style.opacity;
          return o === "" ? 1 : parseFloat(o);
        });
      // The flow stays: the newest letters are not in yet. With reduced
      // motion there is no flow, so everything is.
      if (reduced) expect(await lastLetter()).toBe(1);
      else expect(await lastLetter()).toBeLessThan(1);
      // Less than QUIET_SETTLE_MS, so the last word is still unsettled.
      await page.clock.runFor(500);
      const revised = [...run(0, 5), "foxtrots", "golf"];
      await emitTauriEvent(page, "stream-text-event", asEvent(revised));
      await page.clock.runFor(32);
      const fades = await page.evaluate(() => ({
        old: document.querySelectorAll(".paced .wold").length,
        name: getComputedStyle(document.querySelector(".paced .wt.swap")!)
          .animationName,
        text: [...document.querySelectorAll(".paced .wt")]
          .map((e) => e.textContent!.trim())
          .join(" "),
      }));
      expect(fades.text).toBe(revised.slice(0, 6).join(" "));
      if (reduced) {
        expect(fades.old).toBe(0);
        expect(fades.name).toBe("none");
      } else {
        // The old spelling lies over the new one while it fades out.
        expect(fades.old).toBe(1);
        expect(fades.name).toBe("w-in");
      }
    });
  }

  test("the text keeps flowing when the WebView stops painting frames (real time)", async ({
    page,
  }) => {
    // The Ghost Bar never takes focus, and a WebView may stop sending frames
    // to a window it thinks nobody looks at. No frame callback ever runs here.
    await page.addInitScript(() => {
      window.requestAnimationFrame = () => 0;
      window.cancelAnimationFrame = () => {};
    });
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "stream-text-event", asEvent(U1));
    await emitTauriEvent(page, "stream-text-event", asEvent(U2));
    // Every word but the unsettled last shows, fully inked, within a second.
    await expect
      .poll(
        async () => {
          const words = (await page.evaluate(READ_WORDS)) as string[];
          const faint = await page.evaluate(
            () =>
              [...document.querySelectorAll<HTMLElement>(".paced .ch")].filter(
                (c) =>
                  c.style.opacity !== "" && parseFloat(c.style.opacity) < 1,
              ).length,
          );
          return { words: words.length, faint };
        },
        { timeout: 1500 },
      )
      .toEqual({ words: U2.length - 1, faint: 0 });
  });

  test("one-line text stays inside the panel while the panel widens (real time)", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    // Every frame, any letter that shows at all outside the panel's edges.
    await page.evaluate(() => {
      const w = window as unknown as { __outside: string[] };
      w.__outside = [];
      const check = () => {
        const card = document.querySelector(".scard.short");
        if (card) {
          const box = card.getBoundingClientRect();
          for (const c of document.querySelectorAll<HTMLElement>(
            ".paced .ch",
          )) {
            if (c.style.opacity !== "" && parseFloat(c.style.opacity) < 0.05)
              continue;
            const r = c.getBoundingClientRect();
            if (r.left < box.left - 0.5 || r.right > box.right + 0.5)
              w.__outside.push(c.textContent ?? "");
          }
        }
        requestAnimationFrame(check);
      };
      requestAnimationFrame(check);
    });
    // Short enough to stay on one line; the second update widens it a lot at once.
    await emitTauriEvent(page, "stream-text-event", {
      committed: "alpha bravo",
      tentative: "charlie",
    });
    await page.waitForTimeout(700);
    await emitTauriEvent(page, "stream-text-event", {
      committed: "alpha bravo charlie delta echo foxtrot",
      tentative: "golf",
    });
    await page.waitForTimeout(1200);
    const result = await page.evaluate(() => ({
      outside: (window as unknown as { __outside: string[] }).__outside,
      short: !!document.querySelector(".scard.short"),
      words: document.querySelectorAll(".paced .wt").length,
    }));
    expect(result.short).toBe(true);
    // A second with no newer preview lets the tentative last word in too.
    expect(result.words).toBe(7);
    expect(result.outside).toEqual([]);
  });

  test("the caret stays at the end of the visible text, with no gap (real time)", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    // Every frame, how far the caret stands from the last letter with any ink.
    await page.evaluate(() => {
      const w = window as unknown as { __gaps: number[] };
      w.__gaps = [];
      const check = () => {
        const caret = document.querySelector(".scaret");
        const shown = [
          ...document.querySelectorAll<HTMLElement>(".paced .ch"),
        ].filter(
          (c) => c.style.opacity === "" || parseFloat(c.style.opacity) > 0,
        );
        const last = shown[shown.length - 1];
        if (caret && last) {
          const c = caret.getBoundingClientRect();
          const r = last.getBoundingClientRect();
          // Off its line counts as a gap too.
          w.__gaps.push(
            Math.abs(c.bottom - r.bottom) > 6 ? 999 : c.left - r.right,
          );
        }
        loop();
      };
      // Measured once each frame has been painted, so what was drawn counts.
      const loop = () => requestAnimationFrame(() => setTimeout(check, 0));
      loop();
    });
    await emitTauriEvent(page, "stream-text-event", asEvent(U1));
    await page.waitForTimeout(600);
    await emitTauriEvent(page, "stream-text-event", asEvent(U2));
    await page.waitForTimeout(1500);
    const gaps = await page.evaluate(
      () => (window as unknown as { __gaps: number[] }).__gaps,
    );
    expect(gaps.length).toBeGreaterThan(20);
    // A space and the caret's own margin: about 5px at 13px text.
    expect(gaps.filter((g) => g > 6 || g < -1)).toEqual([]);
  });

  test("no long tasks and no layout shift among visible words (real time)", async ({
    page,
  }) => {
    test.setTimeout(30_000);
    await page.addInitScript(() => {
      const w = window as unknown as {
        __longTasks: number[];
        __shifts: { value: number; names: string[]; at: number }[];
        __moved: { frame: number; word: number }[];
        __wrapAt: number;
      };
      w.__wrapAt = -1;
      w.__longTasks = [];
      w.__shifts = [];
      w.__moved = [];
      new PerformanceObserver((list) => {
        for (const e of list.getEntries()) w.__longTasks.push(e.duration);
      }).observe({ type: "longtask", buffered: true });
      new PerformanceObserver((list) => {
        for (const e of list.getEntries() as unknown as {
          value: number;
          startTime: number;
          hadRecentInput: boolean;
          sources: { node?: Node | null }[];
        }[]) {
          if (e.hadRecentInput) continue;
          const names = e.sources.map((s) => {
            const el =
              s.node instanceof Element ? s.node : s.node?.parentElement;
            return el
              ? `${el.tagName.toLowerCase()}.${el.className}${el.closest(".paced") ? " in-words" : ""}`
              : "?";
          });
          w.__shifts.push({ value: e.value, names, at: e.startTime });
        }
      }).observe({ type: "layout-shift", buffered: true });
      // Where each shown word sits on its line, every frame; a word that was
      // already visible must not move (the last two may: a revised word).
      // The one-line panel becomes the wrapped one once, when the text outgrows
      // it (existing behavior): words reflow then, so those frames are skipped.
      let previous: [number, number, boolean][] = [];
      let frame = 0;
      let wrapped = false;
      let settledAt = 0;
      const sample = () => {
        frame++;
        const paced = document.querySelector(".paced");
        const words = paced ? [...paced.querySelectorAll(".w")] : [];
        const origin = paced?.getClientRects()[0];
        const now = words.map((el): [number, number, boolean] => {
          const r = el.getBoundingClientRect();
          // A word whose letters are all still invisible may reflow freely.
          const first = el.querySelector<HTMLElement>(".wt .ch");
          return [
            Math.round(r.left - (origin?.left ?? 0)),
            Math.round(r.top - (origin?.top ?? 0)),
            !!first && first.style.opacity !== "0",
          ];
        });
        const long = !!document.querySelector(".scard.long");
        if (long !== wrapped) {
          wrapped = long;
          settledAt = frame + 3;
          if (long) w.__wrapAt = performance.now();
        }
        for (
          let i = 0;
          frame >= settledAt && i < previous.length - 2 && i < now.length;
          i++
        ) {
          if (
            previous[i][2] &&
            (previous[i][0] !== now[i][0] || previous[i][1] !== now[i][1])
          ) {
            w.__moved.push({ frame, word: i });
          }
        }
        previous = now;
        requestAnimationFrame(sample);
      };
      requestAnimationFrame(sample);
    });
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "recording-ready");
    const start = Date.now();
    for (const u of UPDATES) {
      const wait = u.at - (Date.now() - start);
      if (wait > 0) await page.waitForTimeout(wait);
      await emitTauriEvent(page, "stream-text-event", asEvent(u.words));
    }
    await page.waitForTimeout(1500);
    const seen = await page.evaluate(() => {
      const w = window as unknown as {
        __longTasks: number[];
        __shifts: { value: number; names: string[]; at: number }[];
        __moved: { frame: number; word: number }[];
        __wrapAt: number;
      };
      return {
        wrapAt: w.__wrapAt,
        longTasks: w.__longTasks,
        shifts: w.__shifts,
        moved: w.__moved,
        words: document.querySelectorAll(".paced .wt").length,
      };
    });
    // The previews went quiet for over a second, so the last word of the
    // newest update has entered the text too.
    expect(seen.words).toBe(U5.length);
    expect(seen.longTasks.filter((d) => d > 50)).toEqual([]);
    // Words already on a line never move along it.
    expect(seen.moved).toEqual([]);
    // Layout shift the browser attributes to a word is negligible: words enter
    // the text a burst at a time, so the panel makes its one width change as
    // the first letters fade in (a score of 0.001 is far under the 0.1 that
    // counts as good). The panel itself grows evenly to both sides with the
    // text, which the browser also counts. The one switch from the one-line
    // panel to the wrapped one moves the words onto their lines while the text
    // region opens (440 ms); that one change stays far under 0.1 too.
    const inWords = seen.shifts.filter((s) =>
      s.names.some((n) => n.includes("in-words")),
    );
    const atWrap = (s: { at: number }) =>
      seen.wrapAt >= 0 && s.at >= seen.wrapAt - 50 && s.at <= seen.wrapAt + 500;
    const sum = (list: { value: number }[]) =>
      list.reduce((total, s) => total + s.value, 0);
    expect(sum(inWords.filter((s) => !atWrap(s)))).toBeLessThan(0.001);
    expect(sum(inWords.filter(atWrap))).toBeLessThan(0.02);
    test.info().annotations.push({
      type: "panel layout shift",
      description: String(seen.shifts.reduce((sum, s) => sum + s.value, 0)),
    });
  });
});

const OVERLAY_FADE_SLACK = 400;
