import { test, expect, type Page } from "./test";
import {
  collectErrors,
  emitTauriEvent,
  installTauriMock,
  tauriCalls,
  waitForListener,
  type TauriMockOptions,
} from "./tauriMock";

const OVERLAY_URL = "/src/overlay/index.html";

async function openOverlay(page: Page, options: TauriMockOptions = {}) {
  await installTauriMock(page, options);
  await page.goto(OVERLAY_URL);
  // Every listener the overlay needs is registered before events are sent.
  for (const name of [
    "show-overlay",
    "hide-overlay",
    "overlay-notice",
    "recording-ready",
    "mic-level",
    "model-state-changed",
    "stream-text-event",
    "stream-phase-event",
  ]) {
    await waitForListener(page, name);
  }
}

const card = (page: Page) => page.locator(".scard");

type Internals = {
  __TAURI_INTERNALS__: {
    invoke: (cmd: string, args?: unknown) => Promise<unknown>;
  };
  __release?: () => void;
  __inkAtReport?: number[];
};

/** Holds every settings read until `release`, as a slow backend does. */
const holdSettings = (page: Page) =>
  page.evaluate(() => {
    const w = window as unknown as Internals;
    const invoke = w.__TAURI_INTERNALS__.invoke;
    const released = new Promise<void>((done) => (w.__release = done));
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      if (cmd === "get_app_settings") await released;
      return invoke(cmd, args);
    };
  });

const release = (page: Page) =>
  page.evaluate(() => (window as unknown as Internals).__release!());

test.describe("recording overlay state machine", () => {
  test("renders nothing until it is shown", async ({ page }) => {
    const errors = collectErrors(page);
    await openOverlay(page);
    await expect(page.locator(".ov-stage")).toHaveCount(0);
    expect(errors).toEqual([]);
  });

  test("recording shows the arming waveform, then ready on the first samples", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "recording");
    await expect(card(page)).toHaveClass(/compact/);
    await expect(page.locator(".wf")).toHaveClass(/arming/);
    await expect(page.locator(".appico")).toHaveClass(/arming/);
    await expect(page.locator(".wlabel")).toHaveCount(0);

    await emitTauriEvent(page, "recording-ready");
    await expect(page.locator(".wf")).toHaveClass(/ready/);
    await expect(page.locator(".appico")).toHaveClass(/ready/);
  });

  test("mic levels move the waveform bars", async ({ page }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "recording");
    await emitTauriEvent(page, "recording-ready");
    const bars = page.locator(".wf:not(.dim) i");
    await expect(bars).toHaveCount(9);
    await emitTauriEvent(page, "mic-level", Array(16).fill(1));
    await expect
      .poll(async () =>
        bars.first().evaluate((el) => parseFloat(getComputedStyle(el).height)),
      )
      .toBeGreaterThan(3);
  });

  test("transcribing swaps the waveform for dimmed bars and a label", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "recording");
    await emitTauriEvent(page, "show-overlay", "transcribing");
    await expect(card(page)).toHaveClass(/cworking/);
    await expect(page.locator(".wlabel")).toHaveText("Transcribing…");
    await expect(page.locator(".wf.dim")).toBeVisible();
    await expect(page.locator(".wf.dim i")).toHaveCount(5);
    await expect(page.locator(".wf:not(.dim)")).toHaveCount(0);
  });

  test("processing shows its own label", async ({ page }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "processing");
    await expect(page.locator(".wlabel")).toHaveText("Proofreading…");
  });

  test("a slow model load changes the working label", async ({ page }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "model-state-changed", {
      event_type: "loading_started",
    });
    await emitTauriEvent(page, "show-overlay", "transcribing");
    await expect(page.locator(".wlabel")).toHaveText("Loading Model…");
    await emitTauriEvent(page, "model-state-changed", {
      event_type: "loading_completed",
    });
    await expect(page.locator(".wlabel")).toHaveText("Transcribing…");
  });

  test("a notice replaces the pill content with its title and level", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "recording");
    await emitTauriEvent(page, "overlay-notice", {
      code: "PasteFailed",
      level: "error",
      source: "Dictation",
      detail: null,
    });
    await emitTauriEvent(page, "show-overlay", "notice");
    await expect(page.locator(".nlabel:not(.nprobe)")).toHaveText(
      "Failed to Paste Text",
    );
    await expect(card(page)).toHaveClass(/level-error/);
    await expect(page.locator(".wf")).toHaveCount(0);
  });

  test("a notice that opens the bar shows its whole title", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "overlay-notice", {
      code: "PostProcessFailed",
      level: "warning",
      source: "Dictation",
      detail: null,
    });
    await emitTauriEvent(page, "show-overlay", "notice");
    const label = page.locator(".nlabel:not(.nprobe)");
    await expect(label).toBeVisible();
    await page.waitForTimeout(700);
    expect(
      await label.evaluate((el) => el.scrollWidth - el.clientWidth),
    ).toBeLessThanOrEqual(0);
  });

  test("the page asks for what it missed only once it listens", async ({
    page,
  }) => {
    await openOverlay(page);
    await expect
      .poll(async () =>
        (await tauriCalls(page)).some((c) => c.cmd === "overlay_ready"),
      )
      .toBe(true);
    const order = (await tauriCalls(page)).map((c) => c.cmd);
    expect(order.lastIndexOf("plugin:event|listen")).toBeLessThan(
      order.indexOf("overlay_ready"),
    );
  });

  test("live words are reported once per dictation, and only when the panel shows them", async ({
    page,
  }) => {
    await openOverlay(page);
    const reported = async () =>
      (await tauriCalls(page))
        .filter((c) => c.cmd === "live_words_shown")
        .map((c) => (c.args as { session: number }).session);
    const words = (session: number, committed: string) =>
      emitTauriEvent(page, "stream-text-event", {
        session,
        committed,
        tentative: "",
      });

    // Text for a panel that never opened was not seen.
    await words(3, "good morning everyone");
    await expect.poll(async () => (await tauriCalls(page)).length).toBeTruthy();
    await emitTauriEvent(page, "show-overlay", "streaming");
    await expect(card(page)).toBeVisible();
    expect(await reported()).toEqual([]);

    await words(4, "good morning everyone");
    await expect.poll(reported).toEqual([4]);
    await words(4, "good morning everyone and welcome");
    await expect(page.locator(".paced")).toContainText("welcome");
    expect(await reported()).toEqual([4]);

    // Words that arrive once the panel has folded away are not seen either.
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "stream-phase-event", {
      phase: "working",
      kind: "transcribing",
    });
    await expect(card(page)).toHaveClass(/working/);
    await words(5, "the last words");
    await page.waitForTimeout(400);
    expect(await reported()).toEqual([4]);
  });

  test("words and working that arrive while the bar is still loading stay", async ({
    page,
  }) => {
    await openOverlay(page);
    await holdSettings(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "stream-text-event", {
      session: 1,
      committed: "said before the bar was ready",
      tentative: "",
    });
    await emitTauriEvent(page, "stream-phase-event", {
      phase: "working",
      kind: "transcribing",
    });
    await release(page);
    await expect(page.locator(".paced")).toHaveText(
      "said before the bar was ready",
    );
    await expect(card(page)).toHaveClass(/working/);
  });

  test("words show before recording stops while settings are slow to read", async ({
    page,
  }) => {
    await openOverlay(page);
    await holdSettings(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "stream-text-event", {
      session: 1,
      committed: "said before the bar was ready",
      tentative: "",
    });
    await expect(card(page)).toHaveClass(/\bopen\b/);
    const last = page.locator(".paced .ch").last();
    await expect(last).toBeVisible();
    await expect(last).toHaveCSS("opacity", "1");
  });

  test("a hide during loading is not undone by the show before it", async ({
    page,
  }) => {
    await openOverlay(page);
    await holdSettings(page);
    await emitTauriEvent(page, "show-overlay", "recording");
    await emitTauriEvent(page, "hide-overlay");
    await release(page);
    await page.waitForTimeout(400);
    await expect(card(page)).toHaveCount(0);
  });

  test("words count as shown only once a whole word is on screen", async ({
    page,
  }) => {
    await openOverlay(page);
    await page.evaluate(() => {
      const w = window as unknown as Internals;
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = (cmd, args) => {
        if (cmd === "live_words_shown") {
          // The faintest letter of the first word at the time of the report.
          const word = document.querySelector(".paced")!.firstElementChild!;
          w.__inkAtReport = [word, ...word.querySelectorAll("*")].map((el) =>
            Number(getComputedStyle(el).opacity),
          );
        }
        return invoke(cmd, args);
      };
    });
    await emitTauriEvent(page, "show-overlay", "streaming");
    await expect(card(page)).toBeVisible();
    await emitTauriEvent(page, "stream-text-event", {
      session: 1,
      committed: "extraordinarily",
      tentative: "",
    });
    const ink = () =>
      page.evaluate(() => (window as unknown as Internals).__inkAtReport);
    await expect.poll(ink).toBeDefined();
    expect(Math.min(...(await ink())!)).toBe(1);
  });

  test("a first word taken back while it fades in is not reported", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await expect(card(page)).toBeVisible();
    // Sends the next preview the moment the last letters start to ease in.
    const nextPreviewDuringFade = (session: number, committed: string) =>
      page.evaluate(
        ([session, committed]) => {
          const w = window as unknown as {
            __emitTauriEvent: (e: string, p: unknown) => void;
            __sentInFade?: number;
          };
          const paced = document.querySelector(".paced")!;
          const observer = new MutationObserver(() => {
            const fading = [...paced.querySelectorAll<HTMLElement>(".ch")].some(
              (ch) => ch.style.transition,
            );
            if (!fading) return;
            observer.disconnect();
            w.__sentInFade = session;
            w.__emitTauriEvent("stream-text-event", {
              session,
              committed,
              tentative: "",
            });
          });
          observer.observe(paced, { attributes: true, subtree: true });
        },
        [session, committed] as const,
      );
    const first = (session: number) =>
      emitTauriEvent(page, "stream-text-event", {
        session,
        committed: "extraordinarily",
        tentative: "",
      });
    const reported = async () =>
      (await tauriCalls(page))
        .filter((c) => c.cmd === "live_words_shown")
        .map((c) => (c.args as { session: number }).session);

    const sentInFade = () =>
      page.evaluate(
        () => (window as unknown as { __sentInFade?: number }).__sentInFade,
      );

    await nextPreviewDuringFade(1, "");
    await first(1);
    await expect.poll(sentInFade).toBe(1);
    await expect(page.locator(".paced .w")).toHaveCount(0);
    await page.waitForTimeout(600);
    expect(await reported()).toEqual([]);

    await emitTauriEvent(page, "show-overlay", "streaming");
    await expect(page.locator(".paced .w")).toHaveCount(0);
    await nextPreviewDuringFade(2, "extraordinarily good");
    await first(2);
    await expect.poll(reported).toEqual([2]);
  });

  test("a word put in first place is reported once it has faded in", async ({
    page,
  }) => {
    await openOverlay(page);
    await page.evaluate(() => {
      const w = window as unknown as Internals;
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = (cmd, args) => {
        if (cmd === "live_words_shown") {
          const word = document.querySelector(".paced")!.firstElementChild!;
          w.__inkAtReport = [word, ...word.querySelectorAll("*")].map((el) =>
            Number(getComputedStyle(el).opacity),
          );
        }
        return invoke(cmd, args);
      };
    });
    await emitTauriEvent(page, "show-overlay", "streaming");
    await expect(card(page)).toBeVisible();
    // Puts a word ahead of the first as its last letters start to ease in.
    await page.evaluate(() => {
      const w = window as unknown as {
        __emitTauriEvent: (e: string, p: unknown) => void;
      };
      const paced = document.querySelector(".paced")!;
      const observer = new MutationObserver(() => {
        const fading = [...paced.querySelectorAll<HTMLElement>(".ch")].some(
          (ch) => ch.style.transition,
        );
        if (!fading) return;
        observer.disconnect();
        w.__emitTauriEvent("stream-text-event", {
          session: 1,
          committed: "good morning all",
          tentative: "",
        });
      });
      observer.observe(paced, { attributes: true, subtree: true });
    });
    await emitTauriEvent(page, "stream-text-event", {
      session: 1,
      committed: "morning all",
      tentative: "",
    });
    const ink = () =>
      page.evaluate(() => (window as unknown as Internals).__inkAtReport);
    await expect.poll(ink).toBeDefined();
    await expect(page.locator(".paced .w").first()).toHaveText("good ");
    expect(Math.min(...(await ink())!)).toBe(1);
  });

  test("words written without spaces show while they keep changing", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    const paced = page.locator(".paced");
    let text = "";
    // Every preview comes before a quiet second has passed.
    for (const letter of "今日はとても良い天気") {
      text += letter;
      await emitTauriEvent(page, "stream-text-event", {
        session: 1,
        committed: "",
        tentative: text,
      });
      await page.waitForTimeout(200);
    }
    expect((await paced.textContent())?.trim()).not.toBe("");
  });

  test("a later word's revision does not cut the first word's fade short", async ({
    page,
  }) => {
    await openOverlay(page);
    await page.evaluate(() => {
      const w = window as unknown as Internals;
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = (cmd, args) => {
        if (cmd === "live_words_shown") {
          const word = document.querySelector(".paced")!.firstElementChild!;
          w.__inkAtReport = [word, ...word.querySelectorAll("*")].map((el) =>
            Number(getComputedStyle(el).opacity),
          );
        }
        return invoke(cmd, args);
      };
    });
    await emitTauriEvent(page, "show-overlay", "streaming");
    await expect(card(page)).toBeVisible();
    // Lengthens the second word as the first word's letters start to ease in.
    await page.evaluate(() => {
      const w = window as unknown as {
        __emitTauriEvent: (e: string, p: unknown) => void;
      };
      const paced = document.querySelector(".paced")!;
      const observer = new MutationObserver(() => {
        const fading = [...paced.querySelectorAll<HTMLElement>(".ch")].some(
          (ch) => ch.style.transition,
        );
        if (!fading) return;
        observer.disconnect();
        w.__emitTauriEvent("stream-text-event", {
          session: 1,
          committed: "morning everyone",
          tentative: "",
        });
      });
      observer.observe(paced, { attributes: true, subtree: true });
    });
    await emitTauriEvent(page, "stream-text-event", {
      session: 1,
      committed: "morning a",
      tentative: "",
    });
    const ink = () =>
      page.evaluate(() => (window as unknown as Internals).__inkAtReport);
    await expect.poll(ink).toBeDefined();
    await expect(page.locator(".paced")).toContainText("everyone");
    expect(Math.min(...(await ink())!)).toBe(1);
  });

  test("a translation that couldn't be read is read the next time", async ({
    page,
  }) => {
    let isBroken = true;
    let asked = 0;
    await page.route(/translation[^/]*\.js(on)?($|\?)/, (route) => {
      // English comes with the page.
      if (route.request().url().includes("/locales/en/"))
        return route.continue();
      asked += 1;
      return isBroken ? route.abort() : route.continue();
    });
    await openOverlay(page, { settings: { app_language: "zh-TW" } });
    await emitTauriEvent(page, "show-overlay", "recording");
    await expect(page.getByRole("button", { name: /cancel/i })).toBeVisible();
    await expect.poll(() => asked).toBeGreaterThan(0);
    isBroken = false;
    await emitTauriEvent(page, "show-overlay", "recording");
    await expect(page.getByRole("button", { name: "取消" })).toBeVisible();
    await expect(page.locator("html")).toHaveAttribute("lang", "zh-TW");
  });

  test("an unsupported system language reads in English", async ({ page }) => {
    await openOverlay(page, { settings: { app_language: "de" } });
    await emitTauriEvent(page, "show-overlay", "recording");
    const cancel = page.getByRole("button", { name: "Abbrechen" });
    await expect(cancel).toBeVisible();
    // Restoring the defaults leaves no saved language, on a Finnish system.
    await page.evaluate(() => {
      const w = window as unknown as Internals;
      const invoke = w.__TAURI_INTERNALS__.invoke;
      w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
        if (cmd === "plugin:os|locale") return "fi-FI";
        if (cmd === "get_app_settings") return {};
        return invoke(cmd, args);
      };
    });
    await emitTauriEvent(page, "show-overlay", "recording");
    await expect(page.getByRole("button", { name: /cancel/i })).toBeVisible();
  });

  test("clicking a notice asks the backend to dismiss it", async ({ page }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "overlay-notice", {
      code: "PasteFailed",
      level: "error",
      source: "Dictation",
      detail: null,
    });
    await emitTauriEvent(page, "show-overlay", "notice");
    await card(page).click();
    await expect
      .poll(() =>
        page.evaluate(() =>
          (
            window as unknown as { __tauriCalls: { cmd: string }[] }
          ).__tauriCalls.some((c) => c.cmd === "dismiss_overlay_notice"),
        ),
      )
      .toBe(true);
  });

  test("the cancel button asks the backend to cancel", async ({ page }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "recording");
    await page.getByRole("button", { name: /cancel/i }).click();
    await expect
      .poll(() =>
        page.evaluate(() =>
          (
            window as unknown as { __tauriCalls: { cmd: string }[] }
          ).__tauriCalls.some((c) => c.cmd === "cancel_operation"),
        ),
      )
      .toBe(true);
  });

  const cancelCalls = (page: Page) =>
    page.evaluate(
      () =>
        (
          window as unknown as { __tauriCalls: { cmd: string }[] }
        ).__tauriCalls.filter((c) => c.cmd === "cancel_operation").length,
    );

  test("the X cancels while transcribing", async ({ page }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "recording");
    await emitTauriEvent(page, "show-overlay", "transcribing");
    await expect(page.locator(".wlabel")).toHaveText("Transcribing…");
    expect(await cancelCalls(page)).toBe(0);
    await page.getByRole("button", { name: /cancel/i }).click();
    await expect.poll(() => cancelCalls(page)).toBe(1);
  });

  test("the X cancels a live dictation that is finalizing", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "recording-ready");
    await emitTauriEvent(page, "stream-text-event", {
      committed: "some example words",
      tentative: "",
    });
    await emitTauriEvent(page, "stream-phase-event", {
      phase: "working",
      kind: "transcribing",
    });
    await expect(page.locator(".wlabel")).toHaveText("Transcribing…");
    await page.getByRole("button", { name: /cancel/i }).click();
    await expect.poll(() => cancelCalls(page)).toBe(1);
  });

  test("hide-overlay fades the pill out, then the notice is dropped", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "recording");
    await expect(page.locator(".ov-stage")).toHaveClass(/show/);
    await emitTauriEvent(page, "hide-overlay");
    await expect(page.locator(".ov-stage")).toHaveCount(0);
  });

  test("streaming shows live text, then folds into the working pill", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "recording-ready");
    await emitTauriEvent(page, "stream-text-event", {
      committed: "hello there",
      tentative: "general",
    });
    // Settled words flow in letter by letter; the last word waits until the
    // model has heard another (live_pacing.spec.ts).
    await expect(page.locator(".paced")).toHaveText("hello there");
    await expect(card(page)).toHaveClass(/open/);

    await emitTauriEvent(page, "stream-phase-event", {
      phase: "working",
      kind: "polishing",
    });
    await expect(page.locator(".wlabel")).toHaveText("Proofreading…");
    await expect(card(page)).not.toHaveClass(/open/);
    await expect(card(page)).toHaveClass(/working/);
    // The end of the dictation shows the last word too.
    await expect(page.locator(".paced")).toHaveText("hello there general");
  });

  test("a pause shows the last word without waiting for more speech", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "recording-ready");
    const sent = Date.now();
    await emitTauriEvent(page, "stream-text-event", {
      committed: "",
      tentative: "what's up how you doing",
    });
    // The previews go quiet: nothing comes to settle "doing".
    await expect(page.locator(".paced")).toHaveText("what's up how you");
    await expect(page.locator(".paced")).toHaveText("what's up how you doing", {
      timeout: 3000,
    });
    expect(Date.now() - sent).toBeGreaterThanOrEqual(500);
  });

  test("live text is one color, small, and never faded", async ({ page }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "stream-text-event", {
      committed:
        "one two three four five six seven eight nine ten eleven twelve",
      tentative:
        "thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty",
    });
    await expect(card(page)).toHaveClass(/long/);
    const style = await page.evaluate(() => {
      const css = (sel: string) =>
        getComputedStyle(document.querySelector(sel)!);
      return {
        committed: css(".paced .w:first-child .wt").color,
        tentative: css(".paced .w:last-child .wt").color,
        size: css(".stext-cap").fontSize,
        mask: css(".stext-cap").maskImage,
      };
    });
    expect(style.tentative).toBe(style.committed);
    expect(style.size).toBe("13px");
    expect(style.mask).toBe("none");
  });

  test("long live text wraps onto new lines instead of running off the edge", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "stream-text-event", {
      committed:
        "on the overview page we have a microphone level and it says sound detection is off so why not offer a link",
      tentative: "here",
    });
    await expect(card(page)).toHaveClass(/long/);
    // Every word of the text, revealed or not, sits inside the caption's width.
    await expect
      .poll(() =>
        page.evaluate(() => {
          const cap = document
            .querySelector(".stext-cap")!
            .getBoundingClientRect();
          const words = [...document.querySelectorAll(".paced .w")];
          const tops = new Set(
            words.map((w) => Math.round(w.getBoundingClientRect().top)),
          );
          const overflow = words.some(
            (w) => w.getBoundingClientRect().right > cap.right + 0.5,
          );
          return { lines: tops.size > 1, overflow };
        }),
      )
      .toEqual({ lines: true, overflow: false });
  });

  for (const [name, text] of [
    [
      "many words",
      "the lantern harbor meeting moved to friday please bring the blue folder and the signed forms with you and also the second copy of the budget sheet if you still have it in the cabinet",
    ],
    ["one long address", `and https://example.com/${"quillon-".repeat(25)}`],
  ]) {
    test(`${name} in one update end with the last line whole`, async ({
      page,
    }) => {
      await openOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: text,
        tentative: "",
      });
      const hidden = () =>
        page.locator(".stext-cap").evaluate((el) => ({
          below: Math.round(el.scrollHeight - el.clientHeight - el.scrollTop),
          beside: el.scrollWidth - el.clientWidth,
          scrolls: el.scrollHeight > el.clientHeight,
        }));
      await expect(page.locator(".paced")).toContainText(text.slice(-12));
      await expect
        .poll(hidden, { timeout: 6000 })
        .toEqual({ below: 0, beside: 0, scrolls: true });
    });
  }

  test("scrolling back up holds the text still until it is scrolled down again", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    const words = "the quiet lantern drifts over the harbor ".repeat(8).trim();
    const say = (committed: string) =>
      emitTauriEvent(page, "stream-text-event", { committed, tentative: "" });
    const cap = page.locator(".stext-cap");
    const below = () =>
      cap.evaluate((el) =>
        Math.round(el.scrollHeight - el.clientHeight - el.scrollTop),
      );
    await say(words);
    await expect(card(page)).toHaveClass(/long/);
    await expect.poll(below, { timeout: 6000 }).toBe(0);

    await cap.hover();
    await page.mouse.wheel(0, -60);
    await expect.poll(below).toBeGreaterThan(40);
    await page.waitForTimeout(300);
    const top = await cap.evaluate((el) => el.scrollTop);
    await say(
      `${words} and then it turns back toward the old stone pier again`,
    );
    await expect(page.locator(".paced")).toContainText("pier again");
    await page.waitForTimeout(1000);
    expect(await cap.evaluate((el) => el.scrollTop)).toBe(top);

    await page.mouse.wheel(0, 600);
    await expect.poll(below).toBe(0);
    await say(
      `${words} and then it turns back toward the old stone pier again where the small boats wait for morning light`,
    );
    await expect(page.locator(".paced")).toContainText("morning light");
    await page.waitForTimeout(800);
    expect(await below()).toBe(0);
  });

  test("one-line live text sits centered and the panel grows to it", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "stream-text-event", {
      committed: "",
      tentative: "Hello",
    });
    await expect(card(page)).toHaveClass(/short/);
    const center = async (sel: string) => {
      const b = (await page.locator(sel).boundingBox())!;
      return b.x + b.width / 2;
    };
    await expect
      .poll(async () =>
        Math.abs((await center(".stext-cap p")) - (await center(".scard"))),
      )
      .toBeLessThan(1);
    const narrow = (await card(page).boundingBox())!.width;
    await emitTauriEvent(page, "stream-text-event", {
      committed: "",
      tentative: "Okay, cool. I understand this. Can you make it",
    });
    await expect
      .poll(async () => (await card(page).boundingBox())!.width)
      .toBeGreaterThan(narrow + 100);
    const settledWidth = async () => {
      let last = -1;
      await expect
        .poll(async () => {
          const before = last;
          last = (await card(page).boundingBox())!.width;
          const moving = await card(page).evaluate((el) =>
            el
              .getAnimations()
              .some((animation) => animation.playState === "running"),
          );
          return !moving && last === before;
        })
        .toBe(true);
      return last;
    };
    const wide = await settledWidth();
    // A revision that comes back shorter keeps the panel at its widest.
    await emitTauriEvent(page, "stream-text-event", {
      committed: "",
      tentative: "Okay, cool.",
    });
    await expect(page.locator(".paced")).toHaveText("Okay, cool.");
    await page.waitForTimeout(400);
    expect(await settledWidth()).toBe(wide);
  });

  test("a live notice keeps the transcript and shows the notice row", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "stream-text-event", {
      committed: "kept text",
      tentative: "",
    });
    await emitTauriEvent(page, "overlay-notice", {
      code: "PasteFailed",
      level: "warning",
      source: "Dictation",
      detail: null,
    });
    await emitTauriEvent(page, "show-overlay", "live_notice");
    await expect(page.locator(".nlabel:not(.nprobe)")).toHaveText(
      "Failed to Paste Text",
    );
    await expect(page.locator(".paced")).toContainText("kept text");
    await expect(card(page)).toHaveClass(/level-warning/);
  });
  test("a live notice under a short transcript fits its whole title", async ({
    page,
  }) => {
    await openOverlay(page);
    await emitTauriEvent(page, "show-overlay", "streaming");
    await emitTauriEvent(page, "stream-text-event", {
      committed: "Yes.",
      tentative: "",
    });
    await emitTauriEvent(page, "overlay-notice", {
      code: "PostProcessFailed",
      level: "warning",
      source: "Dictation",
      detail: null,
    });
    await emitTauriEvent(page, "show-overlay", "live_notice");
    const label = page.locator(".nlabel:not(.nprobe)");
    await expect(label).toBeVisible();
    await expect(card(page)).toHaveClass(/short/);
    // Let the width transition settle before measuring.
    await page.waitForTimeout(600);
    const box = async (sel: string) =>
      (await page.locator(sel).first().boundingBox())!;
    const glyph = await box(".nglyph");
    const text = await box(".nlabel:not(.nprobe)");
    const x = await box(".cnotice .xb");
    expect(glyph.x + glyph.width).toBeLessThanOrEqual(text.x);
    expect(text.x + text.width).toBeLessThanOrEqual(x.x);
    const clipped = await label.evaluate(
      (el) => el.scrollWidth > el.clientWidth,
    );
    expect(clipped).toBe(false);
  });
  test.describe("editing the live text", () => {
    const macOverlay = (page: Page) =>
      openOverlay(page, {
        platform: "macos",
        commands: { get_overlay_session: 7 },
      });
    const editCalls = (page: Page) =>
      page.evaluate(() =>
        (
          window as unknown as {
            __tauriCalls: { cmd: string; args: unknown }[];
          }
        ).__tauriCalls.filter((c) => c.cmd === "set_overlay_edit"),
      );

    test("clicking the text edits it in place, and later previews only add a tail", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      // All committed, so every word has settled and shows before the click.
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some content",
        tentative: "",
      });
      await expect(card(page)).toHaveClass(/short/);
      const paragraph = page.locator(".stext-cap p");
      await expect(paragraph).toHaveCSS("cursor", "text");
      await page.waitForTimeout(400); // the width animation settles
      const before = (await paragraph.boundingBox())!;
      const color = await page.evaluate(
        () => getComputedStyle(document.querySelector(".paced .wt")!).color,
      );

      await paragraph.click();
      const edit = page.locator(".sedit");
      await expect(edit).toHaveAttribute("contenteditable", "plaintext-only");
      await expect(edit).toHaveText("get some content");
      await expect(edit).toBeFocused();
      const same = (await paragraph.boundingBox())!;
      expect(Math.abs(same.width - before.width)).toBeLessThan(4);
      expect(Math.abs(same.height - before.height)).toBeLessThan(1);
      expect(await edit.evaluate((el) => getComputedStyle(el).color)).toBe(
        color,
      );

      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("get some context");
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({
          session: 7,
          base: "get some content",
          edited: "get some context",
        });

      // New speech arrives: the edit stays and the new words follow it.
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some context and",
        tentative: "more words",
      });
      await expect(edit).toHaveText("get some context");
      await expect(page.locator(".stail")).toHaveText("and more words");
      await page.waitForTimeout(400);
      const grown = (await paragraph.boundingBox())!;
      expect(grown.width).toBeGreaterThan(same.width);

      // A shorter revision never shrinks the text.
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some context",
        tentative: "",
      });
      await expect(page.locator(".stail")).toHaveCount(0);
      await page.waitForTimeout(400);
      expect((await card(page).boundingBox())!.width).toBeGreaterThanOrEqual(
        grown.width,
      );
      await expect(edit).toHaveText("get some context");

      // A new session starts with the plain preview again.
      await emitTauriEvent(page, "show-overlay", "streaming");
      await expect(page.locator(".sedit")).toHaveCount(0);
    });

    test("a number that was said on reads in the bar as it will be pasted", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "it is 20",
        tentative: "",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      const edit = page.locator(".sedit");
      await expect(edit).toBeFocused();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("it is 21%");
      const paragraph = page.locator(".stext-cap p");
      const speak = (committed: string) =>
        emitTauriEvent(page, "stream-text-event", { committed, tentative: "" });
      await speak("it is 20.5% now");
      await expect(paragraph).toHaveText("it is 21.5% now");
      // More of the number is still written on to what was typed.
      await speak("it is 20.55% now");
      await expect(paragraph).toHaveText("it is 21.55% now");

      // A click in it goes on from what is drawn, and nothing jumps.
      const box = (await edit.boundingBox())!;
      await page.mouse.click(box.x + box.width - 1, box.y + box.height / 2);
      await expect(edit).toBeFocused();
      await expect(paragraph).toHaveText("it is 21.55% now");
      await page.keyboard.press("End");
      await page.keyboard.type("!");
      await expect(paragraph).toHaveText("it is 21.55%! now");
      // The percent sign was typed, so it isn't in what the edit began from.
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({ session: 7, base: "it is 20.55", edited: "it is 21.55%!" });
    });

    test("a sign that was said after an edited number stays through a click", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      const speak = (committed: string) =>
        emitTauriEvent(page, "stream-text-event", { committed, tentative: "" });
      await speak("it is 20");
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      const edit = page.locator(".sedit");
      await expect(edit).toBeFocused();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("it is 21");
      const paragraph = page.locator(".stext-cap p");
      // Drawn as it will be pasted with nothing after it too.
      await speak("it is 20.5%");
      await expect(paragraph).toHaveText("it is 21.5%");
      await speak("it is 20.5% now");
      await expect(paragraph).toHaveText("it is 21.5% now");

      const box = (await edit.boundingBox())!;
      // The bar can still be widening for the new word, and the line moves
      // with it: a click on the edge could land on the words after the edit.
      await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
      await expect(edit).toBeFocused();
      await expect(paragraph).toHaveText("it is 21.5% now");
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({ session: 7, base: "it is 20.5%", edited: "it is 21.5%" });
      await speak("it is 20.5% now and then");
      await expect(paragraph).toHaveText("it is 21.5% now and then");
    });

    // The edit of a number that a later word finishes, up to the click on it.
    const editNumber = async (page: Page, heard: string, typed: string) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      const speak = (committed: string) =>
        emitTauriEvent(page, "stream-text-event", { committed, tentative: "" });
      await speak(heard);
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      const edit = page.locator(".sedit");
      await expect(edit).toBeFocused();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type(typed);
      const click = async () => {
        const box = (await edit.boundingBox())!;
        // The line can still be moving to its new width.
        await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
        await expect(edit).toBeFocused();
      };
      return { speak, click, paragraph: page.locator(".stext-cap p") };
    };

    test("a click leaves an edited number unfinished", async ({ page }) => {
      const { speak, click, paragraph } = await editNumber(page, "20", "21");
      await speak("20.5%");
      await expect(paragraph).toHaveText("21.5%");
      await click();
      await expect(paragraph).toHaveText("21.5%");
      await speak("20.55% now");
      await expect(paragraph).toHaveText("21.55% now");
    });

    for (const [base, typed, heard, shown, more, then] of [
      ["At 5", "At 6", "At 5pm", "At 6pm", "At 5:30 pm now", "At 6:30 pm now"],
      ["20", "21", "20kg", "21kg", "20.5kg now", "21.5kg now"],
      ["20", "21", "20%/year", "21%/year", "20.5%/year", "21.5%/year"],
      ["20", "21", "20% off", "21% off", "20 percent off", "21 percent off"],
      ["20", "21\u20ac", "20%", "21\u20ac", "20.5% now", "21.5\u20ac now"],
      ["20", "-21", "-20.5", "-21.5", "20.55 now", "-21.55 now"],
      ["20", "21%", "20.5%", "21.5%", "20.55 now", "21.55% now"],
    ])
      test(`a clicked number goes on as it is said ("${heard}" to "${more}")`, async ({
        page,
      }) => {
        const { speak, click, paragraph } = await editNumber(page, base, typed);
        await speak(heard);
        await expect(paragraph).toHaveText(shown);
        await click();
        await expect(paragraph).toHaveText(shown);
        await speak(more);
        await expect(paragraph).toHaveText(then);
      });

    test("a sign takes the place of the full stop an edited number had", async ({
      page,
    }) => {
      const { speak, click, paragraph } = await editNumber(page, "20.", "21.");
      await speak("20.5%.");
      await expect(paragraph).toHaveText("21.5%.");
      await click();
      await expect(paragraph).toHaveText("21.5%.");
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({ session: 7, base: "20.5%.", edited: "21.5%." });
    });

    test("a sign keeps its place when the edit it follows is clicked at once", async ({
      page,
    }) => {
      const { speak, click, paragraph } = await editNumber(page, "20.", "21.");
      await speak("20.5% now");
      await expect(paragraph).toHaveText("21.5% now");
      await click();
      await expect(paragraph).toHaveText("21.5% now");
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({ session: 7, base: "20.5%", edited: "21.5%" });
    });

    for (const text of ["20%", "20% now"])
      test(`Select All takes in the sign drawn after an edit ("${text}")`, async ({
        page,
      }) => {
        const { speak, click, paragraph } = await editNumber(page, "20", "21");
        await speak(text);
        await expect(paragraph).toHaveText(text.replace("20", "21"));
        await click();
        await page.keyboard.press("Meta+a");
        await page.keyboard.type("42");
        await expect(paragraph).toHaveText("42");
      });

    for (const [text, sign, at] of [
      ["20.5% now", "%", 4],
      ["20.5\u00b0C, then", "\u00b0", 4],
      ["20.5\u00b0C", "C", 5],
      ["20.5%", "%", 4],
    ] as const)
      test(`a click on the sign after an edit puts the caret there ("${text}", ${sign})`, async ({
        page,
      }) => {
        const { speak, paragraph } = await editNumber(page, "20", "21");
        await speak(text);
        const shown = text.replace("20", "21");
        await expect(paragraph).toHaveText(shown);
        await page.waitForTimeout(400); // the width animation settles
        const box = await paragraph.evaluate((el, sign) => {
          const letters = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
          while (letters.nextNode()) {
            const node = letters.currentNode as Text;
            const i = node.data.indexOf(sign);
            if (i < 0) continue;
            const range = document.createRange();
            range.setStart(node, i);
            range.setEnd(node, i + 1);
            const { left, top, width, height } = range.getBoundingClientRect();
            return { x: left + width * 0.25, y: top + height / 2 };
          }
          throw new Error(`no ${sign}`);
        }, sign);
        await page.mouse.click(box.x, box.y);
        await expect(page.locator(".sedit")).toBeFocused();
        await page.keyboard.type("1");
        await expect(paragraph).toHaveText(
          `${shown.slice(0, at)}1${shown.slice(at)}`,
        );
      });

    test("an edited number at the end is drawn as it will be pasted", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      const speak = (committed: string) =>
        emitTauriEvent(page, "stream-text-event", { committed, tentative: "" });
      await speak("it is 20");
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      await expect(page.locator(".sedit")).toBeFocused();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("it is 21\u20ac");
      await speak("it is 20.5%");
      await expect(page.locator(".stext-cap p")).toHaveText("it is 21.5\u20ac");
    });

    test("an arrow key from the backend opens an edit with the caret one step in", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "hello world",
        tentative: "",
      });
      await page.waitForTimeout(400);
      await waitForListener(page, "overlay-edit-key");
      await emitTauriEvent(page, "overlay-edit-key", "left");
      const edit = page.locator(".sedit");
      await expect(edit).toHaveText("hello world");
      await expect(edit).toBeFocused();
      const offset = await page.evaluate(() => {
        const sel = window.getSelection();
        return sel?.isCollapsed ? sel.anchorOffset : -1;
      });
      expect(offset).toBe(10);
    });

    test("in right-to-left text the arrows move the caret as on screen", async ({
      page,
    }) => {
      await openOverlay(page, {
        platform: "macos",
        settings: { app_language: "he" },
        commands: { get_overlay_session: 7 },
      });
      await emitTauriEvent(page, "show-overlay", "streaming");
      // Invented words.
      await emitTauriEvent(page, "stream-text-event", {
        committed: "זרפ קולן",
        tentative: "",
      });
      await page.waitForTimeout(400);
      await waitForListener(page, "overlay-edit-key");
      await emitTauriEvent(page, "overlay-edit-key", "right");
      const edit = page.locator(".sedit");
      await expect(edit).toBeFocused();
      await expect(page.locator('[dir="rtl"]').first()).toBeVisible();
      const offset = () =>
        page.evaluate(() => window.getSelection()?.anchorOffset);
      // The text ends on the left, so right goes back into it.
      expect(await offset()).toBe(7);
      await page.keyboard.press("ArrowRight");
      expect(await offset()).toBe(6);
      await page.keyboard.press("ArrowLeft");
      expect(await offset()).toBe(7);
    });

    test("select all in an edit takes in the words said since", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some",
        tentative: "content",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      const edit = page.locator(".sedit");
      await page.keyboard.type("!");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some content and",
        tentative: "more words",
      });
      await expect(page.locator(".stail")).toHaveText("and more words");
      await page.waitForTimeout(400);

      // Back in the edit, Select All covers the whole line, so typing
      // replaces all of it.
      await edit.click();
      await page.keyboard.press("Meta+a");
      await expect(page.locator(".stail")).toHaveCount(0);
      const selected = await page.evaluate(
        () => window.getSelection()?.toString() ?? "",
      );
      expect(selected.replace("!", "")).toBe("get some content and more words");
      await page.keyboard.type("all new");
      await expect(edit).toHaveText("all new");
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({
          session: 7,
          base: "get some content and more words",
          edited: "all new",
        });
    });

    test("after one edit, clicking the words said since edits them too", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some",
        tentative: "content",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      const edit = page.locator(".sedit");
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("get some context");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some content and",
        tentative: "more words",
      });
      const tail = page.locator(".stail");
      await expect(tail).toHaveText("and more words");
      await page.waitForTimeout(400);

      // Click inside "more": the tail joins the edit with the caret there.
      const box = (await tail.boundingBox())!;
      await page.mouse.click(box.x + box.width * 0.55, box.y + box.height / 2);
      await expect(tail).toHaveCount(0);
      await expect(edit).toHaveText("get some context and more words");
      await expect(edit).toBeFocused();
      const caret = await page.evaluate(
        () => window.getSelection()?.anchorOffset ?? -1,
      );
      expect(caret).toBeGreaterThan("get some context and".length);
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({
          session: 7,
          base: "get some content and more words",
          edited: "get some context and more words",
        });

      // Typing there changes the newer words, and the backend hears it.
      await page.keyboard.type("!");
      await expect(edit).toHaveText(/^get some context and m\S*!\S* words$/);
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("get some context and fewer words");
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({
          session: 7,
          base: "get some content and more words",
          edited: "get some context and fewer words",
        });
    });

    test("a symbol that joins the edit takes the place of its full stop", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "This is a function.",
        tentative: "",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      const edit = page.locator(".sedit");
      await expect(edit).toBeFocused();
      await emitTauriEvent(page, "stream-text-event", {
        committed: "This is a function/API call.",
        tentative: "",
      });
      await expect(page.locator(".stail")).toHaveText("/API call.");
      await expect(edit).toHaveText("This is a function");
      await expect(page.locator(".stext-cap p")).toHaveText(
        "This is a function/API call.",
      );

      // Nothing was typed, so what joins the edit is no change to learn from.
      const tail = (await page.locator(".stail").boundingBox())!;
      await page.mouse.click(
        tail.x + tail.width * 0.5,
        tail.y + tail.height / 2,
      );
      await expect(page.locator(".stail")).toHaveCount(0);
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({
          session: 7,
          base: "This is a function/API call.",
          edited: "This is a function/API call.",
        });
    });

    test("a comma that comes after the edit is drawn and joins it", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "",
        tentative: "yes",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("sure");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "yes, and",
        tentative: "then",
      });
      const tail = page.locator(".stail");
      await expect(tail).toHaveText(", and then");
      await emitTauriEvent(page, "overlay-edit-key", "left");
      await expect(tail).toHaveCount(0);
      await expect(page.locator(".sedit")).toHaveText("sure, and then");
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({
          session: 7,
          base: "yes, and then",
          edited: "sure, and then",
        });
    });

    test("a mark after an edit that ends in a space is drawn", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "",
        tentative: "yes",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("sure ");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "yes, and",
        tentative: "then",
      });
      const tail = page.locator(".stail");
      expect(await tail.evaluate((el) => el.textContent)).toBe(", and then");
      // Drawn as it will be, with no space before the mark.
      const line = page.locator(".stext-cap p");
      await expect
        .poll(() => line.evaluate((el) => el.textContent))
        .toBe("sure, and then");
      const right = () =>
        line.evaluate((el) => {
          const range = document.createRange();
          range.selectNodeContents(el);
          range.setEndBefore(el.querySelector(".scaret")!);
          return range.getBoundingClientRect().right;
        });
      const before = await right();
      await emitTauriEvent(page, "overlay-edit-key", "left");
      await expect(page.locator(".sedit")).toHaveText("sure, and then");
      expect(Math.abs((await right()) - before)).toBeLessThan(0.5);
    });

    test("a new paragraph after an edit is drawn as it joins", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "",
        tentative: "done.",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("ready. ");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "done.\n\nThen",
        tentative: "go",
      });
      await expect(card(page)).toHaveClass(/long/);
      const line = page.locator(".stext-cap p");
      await expect
        .poll(() => line.evaluate((el) => el.textContent))
        .toBe("ready.\n\nThen go");
      await page.waitForTimeout(600);
      const drawn = () =>
        line.evaluate((el) => {
          const range = document.createRange();
          range.selectNodeContents(el);
          range.setEndBefore(el.querySelector(".scaret")!);
          const box = range.getBoundingClientRect();
          const card = el.closest(".scard")!.getBoundingClientRect();
          return { height: box.height, top: box.top - card.top };
        });
      const before = await drawn();
      expect(before.height).toBeGreaterThan(45);
      expect(before.top).toBeGreaterThan(8);
      await emitTauriEvent(page, "overlay-edit-key", "left");
      await expect(page.locator(".stail")).toHaveCount(0);
      const after = await drawn();
      expect(Math.abs(after.height - before.height)).toBeLessThan(1);
      expect(Math.abs(after.top - before.top)).toBeLessThan(1);
    });

    for (const [name, count] of [
      ["four", 21],
      // The last word ends right at the edge.
      ["exactly four", 24],
      ["seven", 40],
    ] as const)
      test(`the text stays where it is when an edit of ${name} lines begins or joins`, async ({
        page,
      }) => {
        await macOverlay(page);
        await emitTauriEvent(page, "show-overlay", "streaming");
        const said = Array.from({ length: count }, (_, i) => `word${i + 10}`);
        await emitTauriEvent(page, "stream-text-event", {
          committed: said.join(" "),
          tentative: "",
        });
        const cap = page.locator(".stext-cap");
        const scroll = () =>
          cap.evaluate((el) => ({
            top: el.scrollTop,
            left: el.scrollHeight - el.clientHeight - el.scrollTop,
          }));
        await expect(page.locator(".paced")).toContainText(said[count - 1]);
        await page.waitForTimeout(1200);
        const before = await scroll();
        expect(before.top).toBeGreaterThan(0);
        expect(before.left).toBeLessThan(2);

        const box = (await cap.boundingBox())!;
        await page.mouse.click(box.x + 60, box.y + box.height - 27);
        const edit = page.locator(".sedit");
        await expect(edit).toBeFocused();
        await page.waitForTimeout(300);
        expect(Math.abs((await scroll()).top - before.top)).toBeLessThan(2);
        await page.keyboard.type("!");

        // New words join it twice, by arrow.
        for (const next of ["and more", "and still more"]) {
          said.push(...next.split(" "));
          await emitTauriEvent(page, "stream-text-event", {
            committed: said.join(" "),
            tentative: "",
          });
          await expect(page.locator(".stail")).toHaveText(next);
          await page.waitForTimeout(600);
          const joined = await scroll();
          await emitTauriEvent(page, "overlay-edit-key", "left");
          await expect(page.locator(".stail")).toHaveCount(0);
          await page.waitForTimeout(300);
          const now = await scroll();
          expect(Math.abs(now.top - joined.top)).toBeLessThan(2);
          expect(now.left).toBeLessThan(2);
        }
        await page.keyboard.press("ControlOrMeta+a");
        await page.waitForTimeout(200);
        expect((await scroll()).left).toBeLessThan(2);
      });

    test("new words join a text that was all deleted without its mark", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "",
        tentative: "yes",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.press("Backspace");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "yes, and",
        tentative: "then",
      });
      const tail = page.locator(".stail");
      await expect(tail).toHaveCount(1);
      expect(await tail.evaluate((el) => el.textContent)).toBe("and then");
      await tail.click();
      await expect(tail).toHaveCount(0);
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toMatchObject({ edited: "and then" });
    });

    test("the caret shows after a word that fills its line", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      const words = Array.from({ length: 20 }, (_, i) => `word${i + 10}`);
      await emitTauriEvent(page, "stream-text-event", {
        committed: `${words.join(" ")} mom I arm him lip is to him lit fit`,
        tentative: "",
      });
      await expect(page.locator(".paced")).toContainText("lit fit");
      await page.waitForTimeout(1200);
      // Whatever the font's widths, a caret 2.5px past the text column shows.
      const { caret, clip, column } = await page.evaluate(() => {
        const box = (s: string) =>
          document.querySelector(s)!.getBoundingClientRect();
        return {
          caret: box(".scaret").right,
          clip: box(".stext-clip").right,
          column: box(".stext-cap p").right,
        };
      });
      expect(caret).toBeLessThanOrEqual(clip);
      expect(clip - column).toBeGreaterThanOrEqual(2.5);
    });

    // The second one is wider than the narrowest bar, and its words come while
    // the bar is still growing in.
    for (const said of [
      "word10 word11 word12",
      "Okay, cool. I understand this. Can you make it",
    ])
      test(`one line stays where it is when an edit begins: ${said}`, async ({
        page,
      }) => {
        await macOverlay(page);
        await emitTauriEvent(page, "show-overlay", "streaming");
        await emitTauriEvent(page, "stream-text-event", {
          committed: said,
          tentative: "",
        });
        await expect(page.locator(".paced")).toHaveText(said);
        await page.waitForTimeout(1200);
        const start = () =>
          page.evaluate(() => {
            const range = document.createRange();
            range.selectNodeContents(document.querySelector(".stext-cap p")!);
            return range.getBoundingClientRect().left;
          });
        const before = await start();
        await emitTauriEvent(page, "overlay-edit-key", "left");
        await expect(page.locator(".sedit")).toBeFocused();
        await page.waitForTimeout(400);
        expect(Math.abs((await start()) - before)).toBeLessThan(0.6);
      });

    test("an amount said on after the edit joins it whole", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "we paid",
        tentative: "20",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("they paid 20");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "we paid $20",
        tentative: "today",
      });
      await expect(page.locator(".stail")).toHaveText("today");
      await emitTauriEvent(page, "overlay-edit-key", "left");
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({
          session: 7,
          base: "we paid $20 today",
          edited: "they paid $20 today",
        });
    });

    test("an edit that ends in a space keeps one space before new words", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some",
        tentative: "content",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("get some context ");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some content and",
        tentative: "more words",
      });
      const tail = page.locator(".stail");
      await expect(tail).toHaveText("and more words");
      expect(await tail.evaluate((el) => el.textContent)).toBe(
        "and more words",
      );
      await page.waitForTimeout(400);
      // A click at the start of the tail puts the caret there, not one off.
      const box = (await tail.boundingBox())!;
      await page.mouse.click(box.x + 1, box.y + box.height / 2);
      await expect(page.locator(".sedit")).toHaveText(
        "get some context and more words",
      );
      expect(
        await page.evaluate(() => window.getSelection()?.anchorOffset),
      ).toBe("get some context ".length);
    });

    test("a word the preview revises inside an untouched edit is not sent as a fix", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "",
        tentative: "Okay.",
      });
      await page.waitForTimeout(400);
      // An arrow opens the edit; nothing is typed.
      await emitTauriEvent(page, "overlay-edit-key", "down");
      await expect(page.locator(".sedit")).toHaveText("Okay.");
      // The model then hears the first word differently and goes on.
      await emitTauriEvent(page, "stream-text-event", {
        committed: "What the",
        tentative: "share setting",
      });
      const tail = page.locator(".stail");
      await expect(tail).toHaveText("the share setting");
      await page.waitForTimeout(400);

      // A second arrow takes in the new words. What was shown is the base,
      // so the frozen "Okay." is no change of the person's.
      await emitTauriEvent(page, "overlay-edit-key", "left");
      await expect(tail).toHaveCount(0);
      await expect
        .poll(async () => (await editCalls(page)).at(-1)?.args)
        .toEqual({
          session: 7,
          base: "Okay. the share setting",
          edited: "Okay. the share setting",
        });
    });

    test("speaking again after an edit moves the caret back to the end of the line", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some",
        tentative: "content",
      });
      await page.waitForTimeout(400);
      await page.locator(".stext-cap p").click();
      const edit = page.locator(".sedit");
      await expect(edit).toBeFocused();
      await expect(page.locator(".scaret")).toHaveClass(/hidden/);
      await page.keyboard.press("ControlOrMeta+a");
      await page.keyboard.type("get some context");

      await emitTauriEvent(page, "stream-text-event", {
        committed: "get some content and",
        tentative: "more",
      });
      await expect(page.locator(".stail")).toHaveText("and more");
      await expect(edit).not.toBeFocused();
      await expect(edit).toHaveText("get some context");
      const caret = page.locator(".scaret");
      await expect(caret).not.toHaveClass(/hidden/);
      // The end-of-line caret sits after the newest words.
      const tailBox = (await page.locator(".stail").boundingBox())!;
      const caretBox = (await caret.boundingBox())!;
      expect(caretBox.x).toBeGreaterThanOrEqual(tailBox.x + tailBox.width - 1);
    });

    test("a click on the line past the edit puts the caret back in it", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "",
        tentative: "hello there",
      });
      await page.waitForTimeout(400);
      const paragraph = page.locator(".stext-cap p");
      await paragraph.click();
      const edit = page.locator(".sedit");
      await expect(edit).toBeFocused();
      await page.evaluate(() =>
        (document.activeElement as HTMLElement | null)?.blur(),
      );
      const p = (await paragraph.boundingBox())!;
      await page.mouse.click(p.x + p.width - 2, p.y + p.height / 2);
      await expect(edit).toBeFocused();
      await page.keyboard.type("!");
      await expect(edit).toHaveText("hello there!");
    });

    test("a click between digits after Japanese text edits the digit there", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "今日は 会議",
        tentative: "1234",
      });
      await page.waitForTimeout(400);
      const paragraph = page.locator(".stext-cap p");
      await expect(page.locator(".paced")).toHaveText("今日は 会議1234");
      // A letter that is not drawn yet can't be clicked.
      await expect(page.locator(".paced .ch").last()).toHaveCSS("opacity", "1");
      const third = (await page
        .locator(".paced .ch", { hasText: "3" })
        .last()
        .boundingBox())!;
      await page.mouse.click(third.x + 1, third.y + third.height / 2);
      const edit = page.locator(".sedit");
      await expect(edit).toBeFocused();
      await page.keyboard.press("Backspace");
      await expect(paragraph).toHaveText("今日は 会議134");
    });

    test("a click after a new paragraph lands where it was made", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "done\n\nnext",
        tentative: "part",
      });
      await page.waitForTimeout(400);
      const x = (await page
        .locator(".paced .ch", { hasText: "x" })
        .last()
        .boundingBox())!;
      await page.mouse.click(x.x + x.width - 1, x.y + x.height / 2);
      const edit = page.locator(".sedit");
      await expect(edit).toBeFocused();
      await page.keyboard.press("Backspace");
      expect(await edit.evaluate((el) => el.textContent)).toBe(
        "done\n\nnet part",
      );
    });

    test("a click lands where it was made while an earlier word is revised", async ({
      page,
    }) => {
      await macOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "",
        tentative: "in this room 1234",
      });
      await expect(page.locator(".paced")).toHaveText("in this room 1234");
      await page.waitForTimeout(400);
      // The old spelling stays drawn over the new one for the whole test.
      await page.addStyleTag({
        content: ".stext-cap .wold { animation-duration: 60s !important; }",
      });
      await emitTauriEvent(page, "stream-text-event", {
        committed: "",
        tentative: "in that room 1234",
      });
      await expect(page.locator(".paced .wold")).toHaveText("this");
      const at = await page
        .locator(".paced .wt", { hasText: "1234" })
        .evaluate((el) => {
          const letters = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
          const chars: [Text, number][] = [];
          while (letters.nextNode()) {
            const text = letters.currentNode as Text;
            for (let i = 0; i < text.length; i++) chars.push([text, i]);
          }
          const [text, i] = chars[1];
          const range = document.createRange();
          range.setStart(text, i);
          range.setEnd(text, i + 1);
          const box = range.getBoundingClientRect();
          return { x: box.left + 1, y: box.top + box.height / 2 };
        });
      await page.mouse.click(at.x, at.y);
      await expect(page.locator(".sedit")).toBeFocused();
      await page.keyboard.press("Backspace");
      await expect(page.locator(".stext-cap p")).toHaveText("in that room 234");
    });

    test("the text is not interactive off macOS", async ({ page }) => {
      await openOverlay(page);
      await emitTauriEvent(page, "show-overlay", "streaming");
      await emitTauriEvent(page, "stream-text-event", {
        committed: "hello there",
        tentative: "",
      });
      await expect(page.locator(".paced")).toHaveText("hello there");
      await page.locator(".stext-cap p").click();
      await expect(page.locator(".sedit")).toHaveCount(0);
      await expect(page.locator(".stext-cap p")).not.toHaveCSS(
        "cursor",
        "text",
      );
    });
  });
});

for (const language of ["en", "hy", "id"]) {
  test(`the working pill holds its whole label inside its window (${language})`, async ({
    page,
  }) => {
    // The compact window (OVERLAY_WIDTH and OVERLAY_HEIGHT in overlay.rs).
    await page.setViewportSize({ width: 320, height: 52 });
    await openOverlay(page, { settings: { app_language: language } });
    for (const state of ["transcribing", "processing"]) {
      await emitTauriEvent(page, "show-overlay", state);
      await expect(page.locator("html")).toHaveAttribute("lang", language);
      const label = page.locator(".wlabel");
      await expect(label).toBeVisible();
      await expect
        .poll(() =>
          card(page).evaluate((el) => {
            const label = el.querySelector(".wlabel")!;
            const box = el.getBoundingClientRect();
            return {
              moving: el
                .getAnimations()
                .some((animation) => animation.playState === "running"),
              cut: label.scrollWidth > label.clientWidth,
              outside: box.left < 12 || box.right > innerWidth - 12,
            };
          }),
        )
        .toEqual({ moving: false, cut: false, outside: false });
    }
  });
}
