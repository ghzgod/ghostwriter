import type { Page } from "@playwright/test";

/**
 * Something on the page that moved without being dragged: text that appeared
 * or went away and pushed its neighbors. Read from the browser's own layout
 * shift reports (the Layout Instability API).
 */
export interface LayoutShift {
  /** Milliseconds since the page loaded. */
  at: number;
  /** Whether a click or key press came in the 500 ms before it. */
  afterInput: boolean;
  /** What moved, with its top-left corner and size before and after. */
  moved: { node: string; from: number[]; to: number[] }[];
}

/** Starts recording layout shifts on every page this test opens. */
export const watchLayoutShifts = (page: Page) =>
  page.addInitScript(() => {
    const w = window as unknown as { __layoutShifts: unknown[] };
    w.__layoutShifts = [];
    const describe = (node: Node | null) => {
      if (!(node instanceof Element)) return node?.nodeName ?? "?";
      const id = node.id ? `#${node.id}` : "";
      const testId = node.getAttribute("data-testid");
      const text = (node.textContent ?? "").trim().slice(0, 40);
      return `${node.tagName.toLowerCase()}${id}${
        testId ? `[data-testid=${testId}]` : ""
      } "${text}"`;
    };
    const rect = (r: DOMRectReadOnly) =>
      [r.x, r.y, r.width, r.height].map(Math.round);
    type Entry = PerformanceEntry & {
      hadRecentInput: boolean;
      sources?: {
        node: Node | null;
        previousRect: DOMRectReadOnly;
        currentRect: DOMRectReadOnly;
      }[];
    };
    new PerformanceObserver((list) => {
      for (const entry of list.getEntries() as Entry[]) {
        w.__layoutShifts.push({
          at: Math.round(entry.startTime),
          afterInput: entry.hadRecentInput,
          moved: (entry.sources ?? []).map((s) => ({
            node: describe(s.node),
            from: rect(s.previousRect),
            to: rect(s.currentRect),
          })),
        });
      }
    }).observe({ type: "layout-shift", buffered: true });
  });

/** Every shift recorded since the page loaded or since the last call. */
export const takeLayoutShifts = async (page: Page): Promise<LayoutShift[]> => {
  // Shift reports arrive after the frame that moved; let two frames pass.
  await page.evaluate(
    () =>
      new Promise((done) =>
        requestAnimationFrame(() => requestAnimationFrame(done)),
      ),
  );
  return page.evaluate(() => {
    const w = window as unknown as { __layoutShifts: LayoutShift[] };
    return w.__layoutShifts.splice(0);
  });
};

/**
 * The shifts that pushed something: an element that kept neither its top nor
 * its bottom edge, or neither its left nor its right edge. A box that grows
 * or shrinks from one fixed edge as its own content changes ("Ready" to
 * "Listening", a row added to a list pinned to the bottom) is not pushed.
 */
export const pushedShifts = (shifts: LayoutShift[]): LayoutShift[] =>
  shifts
    .map((s) => ({
      ...s,
      moved: s.moved.filter(({ from, to }) => {
        const [x0, y0, w0, h0] = from;
        const [x1, y1, w1, h1] = to;
        const near = (a: number, b: number) => Math.abs(a - b) <= 1;
        const keptX = near(x0, x1) || near(x0 + w0, x1 + w1);
        const keptY = near(y0, y1) || near(y0 + h0, y1 + h1);
        return !keptX || !keptY;
      }),
    }))
    .filter((s) => s.moved.length > 0);
