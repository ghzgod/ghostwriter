import type { Page } from "@playwright/test";

/**
 * Push buttons on the page that don't fit their label: wider than the label
 * plus the button's own padding and border (or its minimum width), or with
 * the label off center. A button sharing its group's width on purpose
 * (data-shared-width) may be wider. Labels hidden only to hold the width
 * count toward the width but not toward centering.
 */
export const misfitButtons = (page: Page) =>
  page.evaluate(() =>
    Array.from(document.querySelectorAll<HTMLElement>("button[data-push]"))
      .map((b) => {
        const box = b.getBoundingClientRect();
        const css = getComputedStyle(b);
        if (!box.width || !box.height || css.visibility !== "visible") return;
        const range = document.createRange();
        range.selectNodeContents(b);
        const label = range.getBoundingClientRect();
        if (!label.width) return;
        // What's actually drawn: visible text and icons, not width holders.
        const drawn = { left: Infinity, right: -Infinity };
        const walk = document.createTreeWalker(b, NodeFilter.SHOW_ALL);
        for (let n = walk.nextNode(); n; n = walk.nextNode()) {
          const host = n instanceof Element ? n : n.parentElement;
          if (!host || getComputedStyle(host).visibility !== "visible")
            continue;
          let r: DOMRect | undefined;
          if (n.nodeType === Node.TEXT_NODE && n.textContent?.trim()) {
            const t = document.createRange();
            t.selectNodeContents(n);
            r = t.getBoundingClientRect();
          } else if (
            n instanceof SVGSVGElement ||
            n instanceof HTMLImageElement
          ) {
            r = n.getBoundingClientRect();
          }
          if (!r?.width) continue;
          drawn.left = Math.min(drawn.left, r.left);
          drawn.right = Math.max(drawn.right, r.right);
        }
        const px = (v: string) => parseFloat(v) || 0;
        const frame =
          px(css.paddingLeft) +
          px(css.paddingRight) +
          px(css.borderLeftWidth) +
          px(css.borderRightWidth);
        const fits = Math.max(px(css.minWidth), label.width + frame);
        const tooWide =
          !b.hasAttribute("data-shared-width") && box.width > fits + 1;
        const offCenter =
          drawn.right > drawn.left &&
          label.width + frame <= box.width + 1 &&
          Math.abs(
            (drawn.left + drawn.right) / 2 - (box.left + box.width / 2),
          ) > 1;
        if (!tooWide && !offCenter) return;
        return {
          button: (b.getAttribute("aria-label") ?? b.textContent ?? "").slice(
            0,
            40,
          ),
          width: Math.round(box.width),
          fits: Math.round(fits),
          drawnLeft: Math.round(drawn.left - box.left),
          drawnRight: Math.round(box.right - drawn.right),
        };
      })
      .filter((m) => m !== undefined),
  );
