import { test, expect } from "./test";
import { EMAIL_PATTERN, installTauriMock } from "./tauriMock";
import { IN_USE_ID, speechModels } from "./modelFixtures";

const LONG = "Quillmark Unified English Speech 0.6B Extended Edition";

test("a long model name keeps its beginning in a right-to-left page", async ({
  page,
}) => {
  const id = IN_USE_ID();
  await installTauriMock(page, {
    settings: { app_language: "ar", selected_model: id },
    commands: {
      get_available_models: speechModels().map((m) =>
        m.id === id ? { ...m, name: LONG } : m,
      ),
      get_current_model: id,
    },
  });
  await page.goto("/");
  const name = page.locator(`button span[title="${LONG}"]`);
  await expect(name).toBeVisible();
  const { cut, startAt, endPast } = await name.evaluate((el) => {
    const range = document.createRange();
    range.selectNodeContents(el);
    const text = range.getBoundingClientRect();
    const box = el.getBoundingClientRect();
    return {
      cut: el.scrollWidth > el.clientWidth,
      startAt: Math.round(text.left - box.left),
      endPast: text.right > box.right,
    };
  });
  expect(cut).toBe(true);
  expect(startAt).toBe(0);
  expect(endPast).toBe(true);
});

test("small accent-colored words read on their tint, whatever the accent", async ({
  page,
}) => {
  await installTauriMock(page, {
    settings: {
      spoken_patterns: [EMAIL_PATTERN],
    },
  });
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    await page.goto("/");
    await page.locator('p[title="Dictionary"]').click();
    await page.getByRole("tab", { name: "Patterns" }).click();
    const chip = page.locator("span.text-accent-text").first();
    await expect(chip).toBeVisible();
    const ratio = await chip.evaluate((el) => {
      const cv = document.createElement("canvas").getContext("2d", {
        willReadFrequently: true,
      })!;
      const paint = (colors: string[]) => {
        cv.clearRect(0, 0, 1, 1);
        for (const color of colors) {
          cv.fillStyle = color;
          cv.fillRect(0, 0, 1, 1);
        }
        return [...cv.getImageData(0, 0, 1, 1).data].slice(0, 3);
      };
      const light = (rgb: number[]) => {
        const [r, g, b] = rgb.map((v) =>
          v / 255 <= 0.04045
            ? v / 255 / 12.92
            : ((v / 255 + 0.055) / 1.055) ** 2.4,
        );
        return 0.2126 * r + 0.7152 * g + 0.0722 * b;
      };
      const layers: string[] = [];
      for (let p: Element | null = el; p; p = p.parentElement)
        layers.unshift(getComputedStyle(p).backgroundColor);
      const [low, high] = [
        light(paint(layers)),
        light(paint([getComputedStyle(el).color])),
      ].sort((a, b) => a - b);
      return (high + 0.05) / (low + 0.05);
    });
    expect(ratio, colorScheme).toBeGreaterThanOrEqual(4.5);
  }
});

test("chips on a row under the pointer read in every accent", async ({
  page,
}) => {
  await installTauriMock(page, {
    settings: { spoken_patterns: [EMAIL_PATTERN] },
  });
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    await page.goto("/");
    await page.locator('p[title="Dictionary"]').click();
    await page.getByRole("tab", { name: "Patterns" }).click();
    const chip = page.locator("span.text-accent-text").first();
    await expect(chip).toBeVisible();
    await chip.hover();
    // The accents macOS offers.
    for (const accent of [
      "#007aff",
      "#a550a7",
      "#f74f9e",
      "#ff5257",
      "#f7821b",
      "#ffc600",
      "#62ba46",
      "#8c8c8c",
    ]) {
      await page.evaluate((color) => {
        document.documentElement.style.setProperty("--accent", color);
        window.dispatchEvent(new Event("focus"));
      }, accent);
      await page.waitForTimeout(250); // the row's own color fades
      const shot = (await chip.screenshot()).toString("base64");
      const ratio = await chip.evaluate(async (el, png) => {
        const image = new Image();
        image.src = `data:image/png;base64,${png}`;
        await image.decode();
        const canvas = document.createElement("canvas");
        [canvas.width, canvas.height] = [image.width, image.height];
        const cv = canvas.getContext("2d", { willReadFrequently: true })!;
        cv.drawImage(image, 0, 0);
        // The chip's padding, clear of its letters and its round corners.
        const tint = [...cv.getImageData(image.width >> 1, 1, 1, 1).data].slice(
          0,
          3,
        );
        cv.fillStyle = getComputedStyle(el).color;
        cv.fillRect(0, 0, 1, 1);
        const words = [...cv.getImageData(0, 0, 1, 1).data].slice(0, 3);
        const light = (rgb: number[]) => {
          const [r, g, b] = rgb.map((v) =>
            v / 255 <= 0.04045
              ? v / 255 / 12.92
              : ((v / 255 + 0.055) / 1.055) ** 2.4,
          );
          return 0.2126 * r + 0.7152 * g + 0.0722 * b;
        };
        const [low, high] = [light(tint), light(words)].sort((a, b) => a - b);
        return (high + 0.05) / (low + 0.05);
      }, shot);
      expect
        .soft(ratio, `${colorScheme} ${accent}`)
        .toBeGreaterThanOrEqual(4.5);
    }
  }
});
