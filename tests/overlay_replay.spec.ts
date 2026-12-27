import { test, expect } from "./test";
import { installTauriMock } from "./tauriMock";

// The backend sends the show and a dictation's only frame of words before the
// page listens. It keeps both and sends them again once the page asks.
test("words sent once, before the bar listened, still appear", async ({
  page,
}) => {
  await installTauriMock(page);
  await page.addInitScript(() => {
    const w = window as unknown as {
      __TAURI_INTERNALS__: {
        invoke: (cmd: string, args?: unknown) => Promise<unknown>;
      };
      __emitTauriEvent: (event: string, payload: unknown) => void;
    };
    const send = () => {
      w.__emitTauriEvent("show-overlay", "streaming");
      w.__emitTauriEvent("stream-text-event", {
        session: 7,
        committed: "the only words",
        tentative: "",
      });
    };
    send();
    const invoke = w.__TAURI_INTERNALS__.invoke;
    w.__TAURI_INTERNALS__.invoke = async (cmd, args) => {
      const answer = await invoke(cmd, args);
      if (cmd === "overlay_ready") send();
      return answer;
    };
  });
  await page.goto("/src/overlay/index.html");
  const words = page.locator(".paced");
  await expect(words).toHaveText("the only words");

  // In the text alone is not enough: the bar is up, its panel is open, and
  // nothing fades out or clips the words.
  const card = page.locator(".scard");
  await expect(card).toHaveClass(/\bopen\b/);
  await expect(card).not.toHaveClass(/working|leaving/);
  await expect
    .poll(() =>
      words.evaluate((el) => {
        let opacity = 1;
        let { top, bottom, left, right } = el.getBoundingClientRect();
        for (let at: Element | null = el; at; at = at.parentElement) {
          const style = getComputedStyle(at);
          opacity *= style.visibility === "hidden" ? 0 : Number(style.opacity);
          if (at !== el && style.overflow !== "visible") {
            const box = at.getBoundingClientRect();
            top = Math.max(top, box.top);
            bottom = Math.min(bottom, box.bottom);
            left = Math.max(left, box.left);
            right = Math.min(right, box.right);
          }
        }
        // Each letter fades in on its own.
        const letters = [...el.querySelectorAll(".ch")];
        const shown = letters.every((letter) => {
          for (let at = letter; at !== el; at = at.parentElement!) {
            const style = getComputedStyle(at);
            if (style.visibility === "hidden" || Number(style.opacity) < 0.99)
              return false;
          }
          const box = letter.getBoundingClientRect();
          return (
            box.top >= top - 1 &&
            box.bottom <= bottom + 1 &&
            box.left >= left - 1 &&
            box.right <= right + 1
          );
        });
        return (
          letters.length > 0 &&
          shown &&
          opacity > 0.99 &&
          bottom - top >= 10 &&
          right - left >= 40
        );
      }),
    )
    .toBe(true);
});
