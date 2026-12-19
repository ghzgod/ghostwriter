import { test, expect, type Page } from "./test";
import {
  collectErrors,
  emitTauriEvent,
  installTauriMock,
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
    await page.waitForTimeout(400); // the width animation settles
    const wide = (await card(page).boundingBox())!.width;
    // A revision that comes back shorter keeps the panel at its widest.
    await emitTauriEvent(page, "stream-text-event", {
      committed: "",
      tentative: "Okay, cool.",
    });
    await expect(page.locator(".paced")).toHaveText("Okay, cool.");
    await page.waitForTimeout(400);
    expect((await card(page).boundingBox())!.width).toBe(wide);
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
      expect(selected).toMatch(/^get some\S* content!? and more words$/);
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
