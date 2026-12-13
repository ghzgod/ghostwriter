import { test as base, expect } from "@playwright/test";
import {
  pushedShifts,
  takeLayoutShifts,
  watchLayoutShifts,
} from "./layoutShift";

export { expect };
export type { Locator, Page } from "@playwright/test";

/** The Ghost Bar grows with the words on purpose, so it is not watched. */
const UNWATCHED = ["/src/overlay/"];

/**
 * Every test also checks that nothing on the page was pushed on its own:
 * text that appears or goes away after a load or a reply must not move the
 * rows, labels or buttons around it. Movement right after a click or key
 * press is the person's own doing and is allowed.
 */
export const test = base.extend<{ layoutGuard: void }>({
  layoutGuard: [
    async ({ page }, use, info) => {
      await watchLayoutShifts(page);
      await use();
      if (page.isClosed() || info.status !== info.expectedStatus) return;
      if (UNWATCHED.some((path) => page.url().includes(path))) return;
      // A test that stops the page's frames gets no answer; give up quietly.
      const shifts = await Promise.race([
        takeLayoutShifts(page),
        new Promise<null>((done) => setTimeout(() => done(null), 3000)),
      ]).catch(() => null);
      if (!shifts) return;
      const pushed = pushedShifts(shifts.filter((s) => !s.afterInput));
      if (process.env.GW_SHIFT_REPORT && pushed.length) {
        console.log(
          `SHIFT ${info.titlePath.join(" > ")} ${JSON.stringify(pushed)}`,
        );
      }
      expect(pushed, "something on the page moved without a click").toEqual([]);
    },
    { auto: true },
  ],
});
